use humhum_api::client::{DESKTOP_CLIENT_METADATA, ProjectGuard};
use crate::config_store::ConfigStore;
use crate::persistence_queue::{PersistenceQueue, SaveJob};
use crate::vst3_adapters::registry::AdapterRegistry;
use crate::vst3_manager::{
    PreparedRt, RtInstance, Vst3OpenOptions, Vst3WorkerManager, find_plugin_name,
};
use humhum_api::pb::humhum_service_server::HumhumService;
use humhum_api::pb::{
    AgentStatus, BranchReply, BranchRequest, CommandPreview, CommandReply, CommandRequest, ConfigDirRequest,
    ConfigMigrationReply, DaemonInfo, DeviceReply, DeviceRequest, Empty, ExportReply, FilePathRequest, MediaRequest, ProfilesReply,
    PhraseAuditionReply, ProjectLoadUpdate, ProjectNameRequest, ProjectStateResponse, ProjectVersion, RecordingReply, project_load_update,
    RenderReply, RenderRequest, ScanVst3Request, SetVst3ParamReply, SetVst3ParamRequest, SettingsReply,
    SettingsRequest, StateUpdateEvent, StatusReply, TelemetryFrame, TrackMeter, TransportReply,
    TransportRequest, Vst3AdapterReply, Vst3AdapterRequest, Vst3InstanceRequest, Vst3ParamsReply,
    Vst3PluginsReply, Vst3ScanJobRequest, Vst3ScanProgressReply,
};
use humhum_audio::{AudioAssetCache, AudioAssetSnapshot, AudioEngineSlot, AudioError, OfflineBounceEngine, RealtimeAudioEngine};
use humhum_compiler::{CompiledPlan, compile_with_options, compile_with_vst3};
use humhum_schema::device::{AudioBackend, AudioSettings, RecordCommand};
use humhum_schema::diagnostics::TrackIssue;
use humhum_schema::agent::PhraseAudition;
use humhum_schema::vst3::{Vst3ScanProgress, Vst3ScanStatus};
use humhum_schema::{
    BeatRange, BranchCommand, Clip, ClipId, Command, DspSlot, InstrumentProfile, LiveParamCommand,
    PluginInstanceId, ProjectState, SPECTRUM_BAND_COUNT, StateDiffEvent, StatePatch, TrackId,
    TransportCommand,
};
use humhum_state::{ProjectStore, StateError};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_stream::Stream;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

pub(crate) fn project_guard<T>(request: &Request<T>) -> Result<Option<ProjectGuard>, Status> {
    request.metadata().get_bin("humhum-project-guard-bin").map(|value| {
        let bytes = value.to_bytes().map_err(|_| Status::invalid_argument("invalid project guard metadata"))?;
        serde_json::from_slice(&bytes).map_err(|_| Status::invalid_argument("invalid project guard"))
    }).transpose()
}

pub(crate) fn is_desktop_client<T>(request: &Request<T>) -> bool {
    request
        .metadata()
        .get(DESKTOP_CLIENT_METADATA)
        .is_some_and(|value| value == "1")
}

#[derive(Clone)]
pub(crate) struct StateNotification {
    base: StateUpdateEvent,
    full_state: Arc<ProjectState>,
    ui_patch: Arc<StatePatch>,
}

impl StateNotification {
    pub(crate) fn new(
        base: StateUpdateEvent,
        full_state: Arc<ProjectState>,
        ui_patch: Arc<StatePatch>,
    ) -> Self {
        Self { base, full_state, ui_patch }
    }

    pub(crate) fn into_event(self, desktop: bool) -> Result<StateUpdateEvent, Status> {
        let mut event = self.base;
        if desktop {
            event.state_patch_json = serde_json::to_string(self.ui_patch.as_ref())
                .map_err(|error| Status::internal(error.to_string()))?;
            event.state_json.clear();
        } else {
            event.state_json = serde_json::to_string(self.full_state.as_ref())
                .map_err(|error| Status::internal(error.to_string()))?;
            event.state_patch_json.clear();
        }
        Ok(event)
    }
}

struct PlaybackPublication {
    plan: Arc<CompiledPlan>,
    issues: Option<Vec<TrackIssue>>,
    desktop_reply: bool,
    clear_live: Option<LiveParamCommand>,
}

fn find_clip(state: &ProjectState, clip_id: ClipId) -> Option<(TrackId, &Clip)> {
    state.tracks.iter().find_map(|track| {
        track
            .clips
            .iter()
            .find(|clip| clip.id == clip_id)
            .map(|clip| (track.id, clip))
    })
}

pub(crate) fn build_ui_patch(
    prev: &ProjectState,
    next: &ProjectState,
    diffs: &[StateDiffEvent],
) -> StatePatch {
    if let [diff] = diffs {
        match diff.kind.as_str() {
            "update_track_mixer" => {
                if let Some(track_id) = diff.affected_track_id
                    && let Some(track) = next.tracks.iter().find(|t| t.id == track_id)
                {
                    return StatePatch::TrackMixer {
                        track_id,
                        mixer: track.mixer.clone(),
                    };
                }
            }
            "update_track_meta" => {
                if let Some(track_id) = diff.affected_track_id
                    && let Some(track) = next.tracks.iter().find(|t| t.id == track_id)
                {
                    return StatePatch::TrackMeta {
                        track_id,
                        name: track.name.clone(),
                        color: track.color.clone(),
                        color_mode: track.color_mode,
                    };
                }
            }
            "insert_dsp_slot" | "update_dsp_slot" | "remove_dsp_slot" | "reorder_dsp_chain" => {
                match diff.affected_track_id {
                    Some(track_id) => {
                        if let Some(track) = next.tracks.iter().find(|t| t.id == track_id) {
                            return StatePatch::TrackDsp {
                                track_id,
                                dsp_chain: track.dsp_chain.clone(),
                            };
                        }
                    }
                    None => {
                        return StatePatch::MasterBus {
                            master: next.master.clone(),
                        };
                    }
                }
            }
            "update_master_bus" => {
                return StatePatch::MasterBus {
                    master: next.master.clone(),
                };
            }
            "add_clip" | "move_resize_clip" | "rename_clip" | "set_clip_muted" | "upsert_notes"
            | "patch_notes" | "delete_notes" | "edit_midi_events" | "set_expression_lane"
            | "set_audio_warp" | "set_drum_recipe" => {
                if let Some(clip_id) = diff.affected_clip_id
                    && let Some((track_id, clip)) = find_clip(next, clip_id)
                {
                    return StatePatch::ClipUpsert {
                        track_id,
                        clip: Box::new(clip.clone()),
                    };
                }
            }
            "delete_clip" => {
                if let (Some(track_id), Some(clip_id)) =
                    (diff.affected_track_id, diff.affected_clip_id)
                {
                    return StatePatch::ClipRemove { track_id, clip_id };
                }
            }
            "transfer_clip" => {
                if let Some(clip_id) = diff.affected_clip_id
                    && let (Some((from_track_id, _)), Some((to_track_id, clip))) =
                        (find_clip(prev, clip_id), find_clip(next, clip_id))
                {
                    return StatePatch::ClipTransfer {
                        from_track_id,
                        to_track_id,
                        clip: Box::new(clip.clone()),
                    };
                }
            }
            "set_project_meta" | "set_tempo" | "set_time_signature" | "set_key_signature"
            | "set_loop_region" | "set_project_end" | "upsert_section" | "delete_section" | "upsert_chord"
            | "delete_chord" | "import_midi_tempo" => {
                return StatePatch::Global {
                    global: next.global.clone(),
                };
            }
            "set_automation_lane" => {
                return StatePatch::Automation {
                    automation: next.automation.clone(),
                };
            }
            _ => {}
        }
    }
    StatePatch::FullSnapshot {
        state: Box::new(next.clone()),
    }
}

fn scan_progress_reply(
    progress: impl Into<Option<Vst3ScanProgress>>,
) -> Result<Response<Vst3ScanProgressReply>, Status> {
    let progress_json = serde_json::to_string(&progress.into())
        .map_err(|error| Status::internal(error.to_string()))?;
    Ok(Response::new(Vst3ScanProgressReply { progress_json }))
}

mod gesture;
pub(crate) mod handoff;
mod project_open;
mod workspace;
use humhum_schema::project_load::{ProjectLoadProgress, ProjectLoadStage};
use humhum_schema::startup::StartupProgress;
use project_open::{ProjectLoadReporter, ProjectOpening};

pub(crate) fn playback_track_issues(state: &ProjectState, routing: &PreparedRt, assets: &AudioAssetSnapshot) -> Vec<TrackIssue> {
    let mut issues = routing.track_issues(state);
    issues.extend(assets.track_issues().iter().cloned().map(|mut issue| {
        if let Some(frozen) = state.frozen_outputs.iter().find(|output| Some(output.playback_id()) == issue.track_id) {
            issue.track_id = Some(frozen.track_id);
        }
        issue
    }));
    issues.sort();
    issues.dedup();
    issues
}

pub struct DaemonCore {
    pub(crate) automation_pass: Option<crate::automation_write::Pass>,
    pub store: ProjectStore,
    pub profiles: HashMap<String, InstrumentProfile>,
    pub current_plan: Arc<CompiledPlan>,
    pub asset_cache: AudioAssetCache,
    pub(crate) track_issues: Vec<TrackIssue>,
    pub is_playing: bool,
    pub playhead_beat: f64,
    pub loop_enabled: bool,
    monitor_gates: std::collections::HashMap<humhum_schema::TrackId, bool>,
    monitor_loop: Option<humhum_schema::BeatRange>,
    pub(crate) transport_generation: u64,
    metronome_enabled: bool,
    project_session: uuid::Uuid,
    project_path: Option<PathBuf>,
    lab_lease: Option<Arc<std::fs::File>>,
    startup_error:Option<String>,
    pending_edit: Option<u64>,
    unsaved_checkpoints: std::collections::HashSet<String>,
    pub(crate) event_sequence: u64,
    pub(crate) audio_settings: AudioSettings,
}

impl DaemonCore {
    pub(crate) fn track_issues_json(&self) -> Result<String, Status> {
        serde_json::to_string(&self.track_issues).map_err(|error| Status::internal(error.to_string()))
    }

    pub(crate) fn project_version(&self) -> ProjectVersion {
        ProjectVersion {
            session_id: self.project_session.to_string(),
            branch: self.store.active_branch().into(),
            revision: self.store.revision(),
            sequence: self.event_sequence,
            head_commit: self.store.head_commit().to_owned(),
        }
    }

    pub(crate) fn check_version(&self, expected: Option<&ProjectVersion>) -> Result<(), Status> {
        if expected.is_some_and(|version| version != &self.project_version()) {
            return Err(Status::failed_precondition(
                "project version changed; refresh and review the edit again",
            ));
        }
        Ok(())
    }

    pub(crate) fn check_guard(&self, guard: Option<&ProjectGuard>) -> Result<(), Status> {
        if let Some(guard) = guard {
            self.check_binding(guard)?;
            if guard.exact {
                self.check_version(Some(&guard.version))?;
            }
        }
        Ok(())
    }

    fn check_binding(&self, guard: &ProjectGuard) -> Result<(), Status> {
        if guard.version.session_id != self.project_session.to_string()
            || guard.version.branch != self.store.active_branch()
        {
            return Err(Status::failed_precondition("project or branch changed; start a new request in the current project"));
        }
        Ok(())
    }

}

pub struct SharedDaemonState {
    pub core: Mutex<DaemonCore>,
    pub(crate) project_edits: tokio::sync::Mutex<()>,
    pub(crate) persistence: PersistenceQueue,
    pub config: Mutex<ConfigStore>,
    pub audio: AudioEngineSlot,
    pub(crate) recording: Mutex<crate::recording::ProjectRecording>,
    pub vst3: Vst3WorkerManager,
    pub(crate) vst3_scans: crate::vst3_scan::ScanJobs,
    dawproject_imports: Mutex<HashMap<uuid::Uuid, (ProjectVersion, crate::dawproject::PreparedImport)>>,
    pub(crate) instruments: RwLock<crate::vst3_adapters::catalog::Catalog>,
    pub(crate) knowledge: Mutex<humhum_knowledge::Library>,
    pub app_root: PathBuf,
    pub render_lock: Mutex<()>,
    pub(crate) vocal: crate::vocal::Runtime,
    vocal_generation: std::sync::atomic::AtomicU64,
    pub addr: String,
    pub(crate) state_tx: broadcast::Sender<StateNotification>,
    pub telemetry_tx: broadcast::Sender<TelemetryFrame>,
    pub shutdown_tx: watch::Sender<bool>,
    force_headless: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectPreset {
    #[default]
    Welcome,
    Demo,
    BluesJazz,
}

impl SharedDaemonState {
    pub(crate) fn diffsinger_roots(&self) -> Vec<PathBuf> {
        let cfg=self.config.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let settings = cfg.settings();
        humhum_vocal::diffsinger::resolved_search_roots(
            &settings.paths.diffsinger_search_paths,
            settings.paths.include_default_diffsinger_paths.then(||cfg.locations().voicebanks()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn initialize(
        project_path: Option<&Path>,
        profiles_dir: Option<&Path>,
        config_dir: Option<&Path>,
        app_root: Option<&Path>,
        addr: String,
        headless: bool,
        preset: ProjectPreset,
        report: Option<&(dyn Fn(StartupProgress) + Sync)>,
    ) -> Result<Arc<Self>, Box<dyn std::error::Error + Send + Sync>> {
        let started = std::time::Instant::now();
        let emit = |project: Option<&str>, stage| {
            if let Some(report) = report {
                report(StartupProgress {
                    project: project.map(str::to_owned),
                    progress: ProjectLoadProgress { elapsed_ms: started.elapsed().as_millis() as u64, stage },
                });
            }
        };
        let read = |path: &Path| project_open::read_project(path, |stage| {
            emit(path.file_stem().and_then(|name| name.to_str()), stage);
        });
        let executable = std::env::current_exe()?;
        let app_root = app_root
            .or_else(|| executable.parent())
            .ok_or("application root unavailable")?;
        let app_root = app_root.canonicalize()?;
        let mut config = ConfigStore::load(humhum_paths::AppPaths::resolve(config_dir,Some(&app_root))?)?;
        let adapters = AdapterRegistry::discover(&app_root,&config.settings().paths.adapter_search_paths);
        config.save_adapter_index(&adapters)?;
        let instruments=crate::vst3_adapters::catalog::Catalog::restore(&config.locations().cache(),&config.cached_plugins(),&adapters);
        for diagnostic in &adapters.diagnostics {
            tracing::warn!(path = %diagnostic.path, "VST3 adapter: {}", diagnostic.message);
        }
        let profiles = load_profiles(profiles_dir.or_else(||config.settings().paths.profiles_directory.as_deref().map(Path::new)))?;
        let mut startup_error=None;
        let mut opened_path=None;
        let mut lab_lease=None;
        let mut restored=None;
        if let Some(path)=project_path{
            let loaded=(|| -> Result<_,StateError>{
                let locations=humhum_paths::ProjectPaths::open(path)?;
                workspace::load_settings(&locations)?;
                let lease=project_open::lease(locations.root())?;
                let store=read(locations.root())?;
                lab_lease=lease;
                Ok((locations.root().to_path_buf(),store))
            })();
            match loaded{
                Ok((root,store))=>{opened_path=Some(root);restored=Some(store);}
                Err(error)=>{startup_error=Some(format!("无法打开 {}：{error}",path.display()));}
            }
        }else if preset!=ProjectPreset::Welcome{
            let store=match preset{
                ProjectPreset::Demo=>ProjectStore::with_demo(),
                ProjectPreset::BluesJazz=>ProjectStore::new(humhum_state::create_blues_jazz_suite_project()),
                ProjectPreset::Welcome=>unreachable!(),
            };
            let dest=config.projects_dir().join(format!("Demo-{}",uuid::Uuid::new_v4()));
            restored=Some(workspace::publish(&store,&dest,None)?);
            opened_path=Some(dest);
        }
        let store=restored.unwrap_or_else(||ProjectStore::new(ProjectState::new("")));
        if let Some(path)=&opened_path{config.set_last_project_path(&path.to_string_lossy())?;}
        let audio_settings = config.settings().preferences.audio.clone();
        let vst3_options = Vst3OpenOptions {
            progressive: config.settings().preferences.vst3_progressive_load,
            lazy_dormant: config.settings().preferences.vst3_lazy_dormant_load,
        };
        let mut initial_state = (*store.current_state()).clone();
        if let Some(root)=&opened_path{
            crate::project_media::resolve_for_io(&mut initial_state,&humhum_paths::ProjectPaths::at(root)?)?;
        }
        initial_state.global.sample_rate = audio_settings.sample_rate.unwrap_or(initial_state.global.sample_rate);
        let mut vst3 = Vst3WorkerManager::new(initial_state.global.sample_rate.max(8_000),&config.locations().temp())?;
        vst3.adapters = RwLock::new(adapters);
        vst3.set_blob_store(store.blobs().clone());
        vst3.set_cached_catalog(config.cached_plugins());
        vst3.set_telemetry_log_dir(Some(config.active_dir().to_path_buf()));
        let project = opened_path.as_ref().map(|_| initial_state.name.as_str());
        let routing = if opened_path.is_some() {
            let plugin_progress = |stage| emit(project, stage);
            vst3.prepare_project_open_with_options(
                &initial_state,
                vst3_options,
                &std::collections::HashSet::new(),
                report.map(|_| &plugin_progress as &(dyn Fn(ProjectLoadStage) + Sync)),
            )
            .map_err(|e| format!("failed to initialize VST3 plugins: {e}"))?
        } else {
            PreparedRt::default()
        };
        let startup_hydration_gen = routing.spawn_hydration_generation;
        emit(project, ProjectLoadStage::CompilingPlayback);
        let initial_plan = Arc::new(compile_with_options(
            &initial_state,
            store.revision(),
            &profiles,
            Some(&routing.context),
            audio_settings.pdc_enabled.unwrap_or(true),
        )?);
        emit(project, ProjectLoadStage::PreparingMedia);
        let mut asset_cache = AudioAssetCache::default();
        let initial_assets = Arc::new(asset_cache.prepare_live_plan(&initial_plan)?);
        let track_issues = playback_track_issues(&initial_state, &routing, &initial_assets);

        emit(project, ProjectLoadStage::ActivatingProject);
        let audio = RealtimeAudioEngine::start_with_settings(
            Arc::clone(&initial_plan),
            Arc::clone(&initial_assets),
            headless,
            routing.bridge(),
            &audio_settings,
        )?;
        vst3.publish_rt(routing);

        let (state_tx, _) = broadcast::channel(64);
        let (telemetry_tx, _) = broadcast::channel(64);
        let (shutdown_tx, _) = watch::channel(false);

        let loop_enabled = false;

        let shared = Arc::new(Self {
            core: Mutex::new(DaemonCore {
                store,
                profiles,
                current_plan: initial_plan,
                automation_pass:None,
                asset_cache,
                track_issues,
                is_playing: false,
                playhead_beat: 0.0,
                transport_generation: 0,
                loop_enabled,
                monitor_gates: Default::default(),
                monitor_loop: None,
                metronome_enabled: false,
                project_session: uuid::Uuid::new_v4(),
                project_path: opened_path,
                lab_lease,
                startup_error,
                pending_edit: None,
                unsaved_checkpoints: Default::default(),
                event_sequence: 0,
                audio_settings,
            }),
            project_edits: tokio::sync::Mutex::new(()),
            persistence: PersistenceQueue::new(),
            knowledge: Mutex::new(humhum_knowledge::Library::new(config.locations())),
            config: Mutex::new(config),
            audio: AudioEngineSlot::new(audio),
            recording: Mutex::new(crate::recording::ProjectRecording::default()),
            vst3,
            vst3_scans: crate::vst3_scan::ScanJobs::default(),
            dawproject_imports: Mutex::new(HashMap::new()),
            instruments: RwLock::new(instruments),
            app_root,
            render_lock: Mutex::new(()),
            vocal: crate::vocal::Runtime::default(),
            vocal_generation: std::sync::atomic::AtomicU64::new(0),
            addr,
            state_tx,
            telemetry_tx,
            shutdown_tx,
            force_headless: headless,
        });
        if let Some(generation) = startup_hydration_gen {
            HumhumGrpcService {
                shared: Arc::clone(&shared),
            }
            .spawn_vst3_hydration(generation);
        }
        Ok(shared)
    }
}

pub fn load_profiles(custom_dir: Option<&Path>) -> std::io::Result<HashMap<String, InstrumentProfile>> {
    let mut map = HashMap::new();

    // Seed built-in defaults so standalone execution always has standard profiles
    for raw in [
        include_str!("../../../resources/profiles/native_keys.toml"),
        include_str!("../../../resources/profiles/native_strings_demo.toml"),
        include_str!("../../../resources/profiles/native_acoustic.toml"),
    ] {
        if let Ok(p) = toml::from_str::<InstrumentProfile>(raw) {
            map.insert(p.id.clone(), p);
        }
    }

    if let Some(dir) = custom_dir {
        let mut files=std::fs::read_dir(dir)?.map(|entry|entry.map(|e|e.path())).collect::<std::io::Result<Vec<_>>>()?;
        files.sort();
        for path in files {
            if path.extension().is_some_and(|s|s=="toml"){
                let prof=toml::from_str::<InstrumentProfile>(&std::fs::read_to_string(&path)?)
                    .map_err(|e|std::io::Error::other(format!("{}: {e}",path.display())))?;
                map.insert(prof.id.clone(),prof);
            }
        }
    }
    Ok(map)
}

#[derive(Clone)]
pub struct HumhumGrpcService {
    pub shared: Arc<SharedDaemonState>,
}

fn audition_selection(state: Arc<ProjectState>, id: uuid::Uuid) -> Option<(Arc<ProjectState>, Option<BeatRange>)> {
    use humhum_schema::{ClipContent, OutputTarget, SoundSource, automation::AutomationTarget};
    if state.id == id {
        return Some((state, None));
    }
    if let Some(section) = state.global.sections.iter().find(|section| section.id.as_uuid() == id) {
        let range = BeatRange { start_beat: section.start_beat, end_beat: section.start_beat + section.duration_beats };
        return Some((state, Some(range)));
    }
    let (track, clip) = state.tracks.iter().find_map(|track| {
        if track.id.as_uuid() == id {
            return Some((track, None));
        }
        track.clips.iter().find(|clip| clip.id.as_uuid() == id).map(|clip| (track, Some(clip)))
    })?;
    let mut selected = track.clone();
    let is_referenced_audio = clip.is_some_and(|clip| matches!(clip.content, ClipContent::Audio(_)));
    let range = if let Some(clip) = clip {
        selected.clips = vec![clip.clone()];
        selected.clips[0].muted = false;
        if is_referenced_audio {
            selected.source = SoundSource::AudioPlayer;
            selected.dsp_chain.clear();
            selected.mixer = Default::default();
            selected.mixer.volume_db = 0.0;
        }
        Some(BeatRange { start_beat: clip.start_beat, end_beat: clip.start_beat + clip.duration_beats })
    } else {
        track.clips.iter().filter(|clip| !clip.muted).map(|clip| BeatRange {
            start_beat: clip.start_beat, end_beat: clip.start_beat + clip.duration_beats,
        }).reduce(|a, b| BeatRange { start_beat: a.start_beat.min(b.start_beat), end_beat: a.end_beat.max(b.end_beat) })
    };
    selected.mixer.output_target = OutputTarget::Master;
    selected.mixer.mute = false;
    selected.mixer.solo = false;
    selected.sends.clear();
    let mut scoped = ProjectState::new(&state.name);
    scoped.id = state.id;
    scoped.global.clone_from(&state.global);
    scoped.master.dsp_chain.clear();
    if !is_referenced_audio {
        scoped.automation.extend(state.automation.iter().filter(|lane| lane.track_id == Some(selected.id)
            && !matches!(lane.target, AutomationTarget::ReverbSend { .. })).cloned());
    }
    scoped.tracks.push(selected);
    Some((Arc::new(scoped), range))
}

fn refresh_vocal_plan(shared: &SharedDaemonState) {
    let roots = shared.diffsinger_roots();
    let Ok(mut core) = shared.core.lock() else { return; };
    let mut state = (*core.store.current_state()).clone();
    state.global.sample_rate = core.current_plan.sample_rate;
    let Ok(project)=core.paths() else{return;};
    let Ok(layers) = shared.vocal.layers(&project,&state, &roots, None) else { return; };
    let previous = core.current_plan.audio_clips.iter().filter(|clip| crate::vocal::is_cache_asset(&project,&clip.file_path));
    if previous.map(|clip| (&clip.file_path, clip.start_sample, clip.track_id))
        .eq(layers.iter().map(|clip| (&clip.file_path, clip.start_sample, clip.track_id)))
    {
        return;
    }
    let mut plan = (*core.current_plan).clone();
    plan.audio_clips.retain(|clip| !crate::vocal::is_cache_asset(&project,&clip.file_path));
    plan.audio_clips.extend(layers);
    match core.asset_cache.prepare_live_plan(&plan) {
        Ok(assets) => {
            let plan = Arc::new(plan);
            match shared.audio.swap_plan(Arc::clone(&plan), Arc::new(assets)) {
                Ok(()) => core.current_plan = plan,
                Err(error) => tracing::warn!(%error, "could not publish vocal playback plan"),
            }
        }
        Err(error) => tracing::warn!(%error, "could not prepare vocal playback assets"),
    }
}

impl HumhumGrpcService {
    pub(crate) async fn create_project(
        &self,
        request: Request<ProjectNameRequest>,
        model: Option<humhum_schema::composition::CompositionModel>,
    ) -> Result<Response<ProjectStateResponse>, Status> {
        let desktop=is_desktop_client(&request);
        let guard=project_guard(&request)?;
        let request=request.into_inner();
        let name=request.name.trim().to_owned();
        let collection=self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.projects_dir();
        let destination=workspace::named_directory(&name,request.directory.as_deref(),&collection)?;
        let _edit=self.shared.project_edits.lock().await;
        self.shared.persistence.flush().await.map_err(Status::internal)?;
        {
            let core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            self.require_recording_stopped()?;
        }
        let target=destination.clone();
        let candidate=tokio::task::spawn_blocking(move || {
            let mut store = ProjectStore::new(ProjectState::new(name));
            if let Some(model) = model {
                store.apply_command(humhum_schema::Command::StartComposition {
                    model, intent: Default::default(),
                }).map_err(|err| Status::invalid_argument(err.to_string()))?;
            }
            workspace::publish(&store, &target, None)
        })
            .await.map_err(|e|Status::internal(e.to_string()))??;
        let mut core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
        core.check_guard(guard.as_ref())?;
        self.require_recording_stopped()?;
        let result=humhum_state::ApplyResult{revision:candidate.revision(),active_branch:candidate.active_branch().into(),
            state:candidate.current_state(),diffs:vec![humhum_schema::StateDiffEvent{kind:"new_project".into(),summary:format!("Created {}",destination.display()),
            affected_track_id:None,affected_clip_id:None}]};
        let lease=project_open::lease(&destination).map_err(|e|Status::failed_precondition(e.to_string()))?;
        self.commit_and_broadcast_locked(&mut core,candidate,result,String::new(),true)?;
        core.lab_lease=lease;
        core.startup_error=None;
        core.project_path=Some(destination.clone());
        self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.set_last_project_path(&destination.to_string_lossy()).map_err(|e|Status::internal(e.to_string()))?;
        Ok(Response::new(Self::build_state_response_locked(&core,desktop)?))
    }

    pub(crate) fn schedule_vocal(&self, preferred: Option<ClipId>) {
        use std::sync::atomic::Ordering;
        let generation = self.shared.vocal_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let shared = Arc::clone(&self.shared);
        tokio::spawn(async move {
            if preferred.is_none() { tokio::time::sleep(std::time::Duration::from_millis(300)).await; }
            if shared.vocal_generation.load(Ordering::Relaxed) != generation { return; }
            let _ = tokio::task::spawn_blocking(move || {
                let roots = shared.diffsinger_roots();
                let Ok(core) = shared.core.lock() else { return; };
                let Ok(project)=core.paths() else{return;};
                let (mut jobs,_) = crate::vocal::entries(&project,&core.store.current_state(), &roots, None);
                let playhead = core.playhead_beat;
                drop(core);
                jobs.sort_by(|a,b| {
                    (Some(b.clip) == preferred).cmp(&(Some(a.clip) == preferred))
                        .then_with(|| (a.start_beat-playhead).abs().total_cmp(&(b.start_beat-playhead).abs()))
                });
                if !jobs.is_empty() { refresh_vocal_plan(&shared); }
                for job in jobs {
                    if shared.vocal_generation.load(Ordering::Relaxed) != generation { break; }
                    if !shared.vocal.render(&shared.app_root,job) { continue; }
                    // A successful result only joins playback if the current score still names its key.
                    refresh_vocal_plan(&shared);
                }
            }).await;
        });
    }

    pub(crate) fn vst3_open_options(&self) -> Vst3OpenOptions {
        self.shared.config.lock().map_or_else(
            |_| Vst3OpenOptions::default(),
            |cfg| Vst3OpenOptions {
                progressive: cfg.settings().preferences.vst3_progressive_load,
                lazy_dormant: cfg.settings().preferences.vst3_lazy_dormant_load,
            },
        )
    }

    pub(crate) fn spawn_vst3_hydration(&self, generation: u64) {
        let project_snapshot = {
            let Ok(core) = self.shared.core.lock() else {
                return;
            };
            let mut state = (*core.store.current_state()).clone();
            state.global.sample_rate = core.current_plan.sample_rate;
            Arc::new(state)
        };
        let shared = Arc::clone(&self.shared);
        let _ = std::thread::Builder::new()
            .name("humhum-vst3-hydrate-coord".into())
            .spawn(move || {
                shared.vst3.run_background_hydration(
                    generation,
                    project_snapshot,
                    || *shared.shutdown_tx.borrow(),
                    || {
                        HumhumGrpcService {
                            shared: Arc::clone(&shared),
                        }
                        .publish_hydrated_vst3_step();
                    },
                );
            });
    }

    pub(crate) fn publish_hydrated_vst3_step(&self) {
        let Ok(mut core) = self.shared.core.lock() else {
            return;
        };
        let mut state = (*core.store.current_state()).clone();
        state.global.sample_rate = core.current_plan.sample_rate;
        let Ok(routing) = self.shared.vst3.snapshot_rt_for_state(&state) else {
            return;
        };
        let rev = core.store.revision();
        let Ok((plan, assets)) = self.compile_playback(&mut core, &state, rev, &routing, None) else {
            return;
        };
        let issues = playback_track_issues(&state, &routing, &assets);
        let pdc_samples = plan.pdc_report.total_latency_samples as u64;
        if let Err(error) = self
            .shared
            .audio
            .swap_vst3_plan(Arc::clone(&plan), assets, routing.bridge())
        {
            tracing::warn!(%error, "could not hot-swap hydrated VST3 playback plan");
            return;
        }
        core.current_plan = plan;
        core.track_issues = issues;
        let Ok(track_issues_json) = core.track_issues_json() else {
            return;
        };
        let Ok(diff_json) = serde_json::to_string(&[StateDiffEvent {
            kind: "vst3_hydration".into(),
            summary: "Updated VST3 plugin hydration".into(),
            affected_track_id: None,
            affected_clip_id: None,
        }]) else {
            return;
        };
        let ui_patch = Arc::new(StatePatch::RuntimeStatus {
            plugin_hydration: routing.hydration_status,
        });
        let full_state = core.store.current_state();
        // Intentionally preserve `core.event_sequence` so background plugin readiness never
        // invalidates in-flight user edits or Agent `expected_version` guards.
        let base = StateUpdateEvent {
            revision: rev,
            active_branch: core.store.active_branch().into(),
            branches: core.store.branch_names(),
            diff_json,
            state_json: String::new(),
            can_undo: core.store.can_undo(),
            can_redo: core.store.can_redo(),
            pdc_samples,
            summary: "Updated VST3 plugin hydration".into(),
            project_version: Some(core.project_version()),
            call_id: String::new(),
            track_issues_json,
            state_patch_json: String::new(),
        };
        let _ = self
            .shared
            .state_tx
            .send(StateNotification::new(base, full_state, ui_patch));
    }

    pub(crate) fn wake_dormant_tracks(&self, track_ids: Option<std::collections::HashSet<TrackId>>) {
        let state = {
            let Ok(core) = self.shared.core.lock() else {
                return;
            };
            let mut s = (*core.store.current_state()).clone();
            s.global.sample_rate = core.current_plan.sample_rate;
            s
        };
        let options = self.vst3_open_options();
        match self
            .shared
            .vst3
            .wake_dormant_tracks(&state, track_ids.as_ref(), options.progressive)
        {
            Ok(Some(prepared)) => {
                let spawn_gen = prepared.spawn_hydration_generation;
                self.publish_hydrated_vst3_step();
                if let Some(generation) = spawn_gen {
                    self.spawn_vst3_hydration(generation);
                }
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "could not wake dormant VST3 tracks"),
        }
    }

    fn require_recording_stopped(&self) -> Result<(), Status> {
        let recording = self.shared.recording.lock().map_err(|_| Status::internal("recording state poisoned"))?;
        if recording.is_recording() {
            return Err(Status::failed_precondition("stop the active recording before changing projects or branches"));
        }
        Ok(())
    }

    fn prepare_plan(
        &self,
        core: &mut DaemonCore,
        candidate: &ProjectStore,
        staged: Option<RtInstance>,
    ) -> Result<(Arc<CompiledPlan>, Arc<AudioAssetSnapshot>, PreparedRt), Status> {
        let mut state = (*candidate.current_state()).clone();
        state.global.sample_rate = core.current_plan.sample_rate;
        let rev = candidate.revision();
        let options = self.vst3_open_options();
        let routing = self
            .shared
            .vst3
            .prepare_rt_with_options(&state, staged, options, &std::collections::HashSet::new())
            .map_err(|e| Status::internal(format!("vst3 sync failed: {e}")))?;
        let (plan, assets) = self.compile_playback(core, &state, rev, &routing, None)?;
        Ok((plan, assets, routing))
    }

    pub(crate) fn compile_playback(
        &self,
        core: &mut DaemonCore,
        state: &ProjectState,
        rev: u64,
        routing: &PreparedRt,
        opening: Option<ProjectOpening<'_>>,
    ) -> Result<(Arc<CompiledPlan>, Arc<AudioAssetSnapshot>), Status> {
        let progress=opening.and_then(|o|o.progress);
        if let Some(progress) = progress { progress.report(ProjectLoadStage::CompilingPlayback); }
        let prepared;
        let state=if let Some(root)=opening.map(|o|Path::new(o.path)).or(core.project_path.as_deref()) {
            prepared=crate::project_media::prepared(state,&humhum_paths::ProjectPaths::at(root).map_err(|e|Status::internal(e.to_string()))?)?;
            &prepared
        } else { state };
        let mut plan = compile_with_options(state, rev, &core.profiles, Some(&routing.context), core.audio_settings.pdc_enabled.unwrap_or(true))
            .map_err(|e| Status::internal(format!("compile failed: {e}")))?;
        if let Some(progress) = progress { progress.report(ProjectLoadStage::PreparingMedia); }
        let roots = self.shared.diffsinger_roots();
        if let Some(root)=opening.map(|o|Path::new(o.path)).or(core.project_path.as_deref()){
            let project=humhum_paths::ProjectPaths::at(root).map_err(|e|Status::internal(e.to_string()))?;
            plan.audio_clips.extend(self.shared.vocal.layers(&project,state,&roots,None).map_err(Status::internal)?);
        }
        let plan = Arc::new(plan);
        let assets = Arc::new(
            core.asset_cache
                .prepare_live_plan(&plan)
                .map_err(|error| Status::failed_precondition(error.to_string()))?,
        );
        assets.prime(plan.tempo_map.beat_to_sample(core.playhead_beat)).map_err(|err| Status::failed_precondition(err.to_string()))?;
        if core.loop_enabled {
            assets.set_loop(core.monitor_loop.map(|r|plan.tempo_map.beat_to_sample(r.start_beat)).or_else(||plan.loop_range_samples.map(|(start,_)|start))).map_err(|err| Status::failed_precondition(err.to_string()))?;
        }
        Ok((plan, assets))
    }

    pub(crate) fn audio_swap(&self, plan: Arc<CompiledPlan>, assets: Arc<AudioAssetSnapshot>, routing: PreparedRt) -> Result<(), Status> {
        let bridge = routing.bridge();
        self.shared.audio.swap_vst3_plan(plan, assets, bridge)
            .map_err(|error| Status::failed_precondition(error.to_string()))?;
        self.shared.vst3.publish_rt(routing);
        let _ = self.shared.audio.set_live_param(LiveParamCommand::ClearAll);
        Ok(())
    }

    fn bind_saved_project(
        &self,
        core: &mut DaemonCore,
        saved: ProjectStore,
        target:&Path,
    ) -> Result<Option<humhum_audio::MediaRebindReceipt>, Status> {
        let previous = crate::project_media::prepared(&core.store.current_state(),&core.paths()?)?;
        let portable = crate::project_media::prepared(&saved.current_state(),&humhum_paths::ProjectPaths::at(target).map_err(|e|Status::internal(e.to_string()))?)?;
        if portable.id != previous.id || saved.head_commit() != core.store.head_commit()
            || saved.active_branch() != core.store.active_branch() || saved.revision() != core.store.revision()
            || saved.branch_heads() != core.store.branch_heads()
        {
            return Err(Status::aborted("saved project changed before its media could be activated"));
        }
        let paths: HashMap<_, _> = portable.all_clips().filter_map(|clip| match &clip.content {
            humhum_schema::ClipContent::Audio(audio) => Some((clip.id, audio.file_path.as_str())),
            _ => None,
        }).collect();
        let mut replacements = HashMap::new();
        for clip in previous.all_clips() {
            if let humhum_schema::ClipContent::Audio(audio) = &clip.content {
                let path = paths.get(&clip.id).ok_or_else(|| Status::data_loss("saved snapshot lost an audio clip"))?;
                if audio.file_path != *path {
                    replacements.insert(audio.file_path.as_str(), *path);
                }
            }
        }
        // Only the backing assets move. Keep the active graph, plugin bridge, and transport settings.
        let origin=core.paths()?;
        let retirement = if core.current_plan.audio_clips.iter().any(|clip| replacements.contains_key(clip.file_path.as_str()) ||crate::vocal::is_cache_asset(&origin,&clip.file_path)) {
            let mut plan = (*core.current_plan).clone();
            plan.audio_clips.retain(|clip|!crate::vocal::is_cache_asset(&origin,&clip.file_path));
            for clip in &mut plan.audio_clips {
                if let Some(path) = replacements.get(clip.file_path.as_str()) {
                    clip.file_path = (*path).to_owned();
                }
            }
            let plan = Arc::new(plan);
            let mut cache = AudioAssetCache::default();
            let assets = Arc::new(cache.prepare_live_plan(&plan)
                .map_err(|error| Status::failed_precondition(error.to_string()))?);
            if core.asset_cache.streaming_stats().is_none() && assets.streaming_stats().is_some() {
                assets.prime(plan.tempo_map.beat_to_sample(core.playhead_beat))
                    .map_err(|error| Status::failed_precondition(error.to_string()))?;
                if core.loop_enabled {
                    assets.set_loop(core.monitor_loop.map(|r|plan.tempo_map.beat_to_sample(r.start_beat)).or_else(||plan.loop_range_samples.map(|(start, _)| start)))
                        .map_err(|error| Status::failed_precondition(error.to_string()))?;
                }
            }
            let receipt = self.shared.audio.rebind_media(&core.current_plan, Arc::clone(&plan), assets)
                .map_err(|error| Status::failed_precondition(error.to_string()))?;
            core.current_plan = plan;
            core.asset_cache = cache;
            Some(receipt)
        } else {
            None
        };
        core.store = saved;
        self.shared.vst3.set_blob_store(core.store.blobs().clone());
        Ok(retirement)
    }

    fn configure_audio(&self, next: &AudioSettings) -> Result<(), Status> {
        if next.sample_rate.is_some_and(|rate| ![44_100, 48_000, 88_200, 96_000].contains(&rate))
            || next.buffer_size.is_some_and(|frames| !(32..=4096).contains(&frames))
        {
            return Err(Status::invalid_argument("unsupported audio sample rate or buffer size"));
        }
        let mut core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
        let mut recording = self.shared.recording.lock().map_err(|_| Status::internal("recording state poisoned"))?;
        if recording.is_recording() {
            return Err(Status::failed_precondition("stop recording before applying device settings"));
        }
        if core.audio_settings == *next {
            return Ok(());
        }
        if core.audio_settings.backend != next.backend || core.audio_settings.output_device != next.output_device
            || core.audio_settings.input_device != next.input_device || core.audio_settings.midi_device != next.midi_device
            || core.audio_settings.sample_rate != next.sample_rate || core.audio_settings.buffer_size != next.buffer_size {
            recording.stop_monitoring(&self.shared.audio);
        }
        if core.audio_settings.backend == next.backend && core.audio_settings.output_device == next.output_device
            && core.audio_settings.sample_rate == next.sample_rate && core.audio_settings.buffer_size == next.buffer_size
        {
            let previous = std::mem::replace(&mut core.audio_settings, next.clone());
            if previous.pdc_enabled != next.pdc_enabled {
                let candidate = core.store.clone();
                match self.prepare_plan(&mut core, &candidate, None).and_then(|(plan, assets, routing)| {
                    self.audio_swap(Arc::clone(&plan), assets, routing)?;
                    Ok(plan)
                }) {
                    Ok(plan) => core.current_plan = plan,
                    Err(error) => { core.audio_settings = previous; return Err(error); }
                }
            }
            return Ok(());
        }
        let previous = core.audio_settings.clone();
        let old_rate = core.current_plan.sample_rate;
        let engine = self.shared.audio.take().map_err(|error| Status::internal(error.to_string()))?;
        let old_headless = engine.is_headless();
        drop(engine);
        let rate = next.sample_rate.unwrap_or_else(|| core.store.current_state().global.sample_rate);
        match self.start_audio(&mut core, next, rate, self.shared.force_headless) {
            Ok(()) => {
                core.audio_settings = next.clone();
                Ok(())
            }
            Err(error) => {
                if let Err(restore) = self.start_audio(&mut core, &previous, old_rate, old_headless) {
                    if let Err(headless) = self.start_audio(&mut core, &previous, old_rate, true) {
                        return Err(Status::internal(format!("device switch failed: {error}; restore failed: {restore}; headless failed: {headless}")));
                    }
                    return Err(Status::failed_precondition(format!("device switch failed: {error}; previous device unavailable: {restore}; running headless")));
                }
                Err(Status::failed_precondition(error))
            }
        }
    }

    fn start_audio(&self, core: &mut DaemonCore, settings: &AudioSettings, rate: u32, force_headless: bool) -> Result<(), String> {
        let mut state = (*core.store.current_state()).clone();
        if let Some(root)=&core.project_path{
            crate::project_media::resolve_for_io(&mut state,&humhum_paths::ProjectPaths::at(root).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        }
        state.global.sample_rate = rate;
        self.shared.vst3.set_sample_rate(rate);
        let options = self.vst3_open_options();
        let routing = self.shared.vst3.prepare_rt_with_options(
            &state,
            None,
            options,
            &std::collections::HashSet::new(),
        )?;
        let spawn_hydration_gen = routing.spawn_hydration_generation;
        let plan = Arc::new(compile_with_options(
            &state, core.store.revision(), &core.profiles, Some(&routing.context), settings.pdc_enabled.unwrap_or(true),
        ).map_err(|error| error.to_string())?);
        let assets = Arc::new(core.asset_cache.prepare_live_plan(&plan).map_err(|error| error.to_string())?);
        let track_issues = playback_track_issues(&state, &routing, &assets);
        let engine = RealtimeAudioEngine::start_with_settings(
            Arc::clone(&plan), assets, force_headless, routing.bridge(), settings,
        ).map_err(|error| error.to_string())?;
        engine.send_transport(TransportCommand::Seek { beat: core.playhead_beat }).map_err(|error| error.to_string())?;
        for (&id,&solo) in &core.monitor_gates {
            engine.send_transport(TransportCommand::SetMonitor {session_id:core.project_session,track_id:Some(id),mute:!solo,solo})
                .map_err(|error|error.to_string())?;
        }
        engine.send_transport(TransportCommand::SetLoop { enabled: core.loop_enabled, range: core.monitor_loop }).map_err(|error| error.to_string())?;
        engine.send_transport(TransportCommand::SetMetronome { enabled: core.metronome_enabled }).map_err(|error| error.to_string())?;
        if core.is_playing {
            engine.send_transport(TransportCommand::Play).map_err(|error| error.to_string())?;
        }
        self.shared.audio.install(engine).map_err(|error| error.to_string())?;
        self.shared.vst3.publish_rt(routing);
        core.current_plan = plan;
        core.track_issues = track_issues;
        if let Some(generation) = spawn_hydration_gen {
            let service = self.clone();
            let _ = std::thread::Builder::new()
                .name("humhum-vst3-audio-restart-hydrate".into())
                .spawn(move || service.spawn_vst3_hydration(generation));
        }
        Ok(())
    }

    fn build_state_response_locked(core: &DaemonCore, _desktop: bool) -> Result<ProjectStateResponse, Status> {
        let state = core.store.current_state();
        let state_json = serde_json::to_string(state.as_ref())
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(ProjectStateResponse {
            revision: core.store.revision(),
            active_branch: core.store.active_branch().to_string(),
            branches: core.store.branch_names(),
            state_json,
            can_undo: core.store.can_undo(),
            can_redo: core.store.can_redo(),
            pdc_samples: core.current_plan.pdc_report.total_latency_samples as u64,
            project_version: Some(core.project_version()),
            track_issues_json: core.track_issues_json()?,
        })
    }

    // Only committed edits advance this marker. Recovery and hydration can
    // publish runtime events without changing what needs to be written.
    pub(crate) fn record_edit_locked(&self, core: &mut DaemonCore, autosave: bool) -> Result<(), Status> {
        core.pending_edit = Some(core.event_sequence);
        if autosave {
            self.enqueue_save_locked(core)?;
        }
        Ok(())
    }

    fn enqueue_save_locked(&self, core: &DaemonCore) -> Result<(), Status> {
        let shared = Arc::downgrade(&self.shared);
        let pending = core.pending_edit;
        let checkpoints = core.unsaved_checkpoints.clone();
        let destination = core.project_path.clone().ok_or_else(|| Status::failed_precondition("no active project"))?;
        self.shared.persistence.enqueue(SaveJob {
            project_session: core.project_session,
            destination,
            store: core.store.clone(),
            on_saved: Some(Arc::new(move |dest, session| {
                if let Some(shared) = shared.upgrade()
                    && let Ok(mut current) = shared.core.lock()
                    && current.project_session == session
                    && current.project_path.as_deref() == Some(dest)
                {
                    current.unsaved_checkpoints.retain(|name| !checkpoints.contains(name));
                    if current.pending_edit == pending {
                        current.pending_edit = None;
                        if let Err(error) = current.store.compact_saved_history(dest) {
                            tracing::warn!(%error, "could not compact saved history");
                        }
                    }
                }
            })),
        }).map_err(Status::internal)
    }

    pub(crate) fn commit_and_broadcast_locked(
        &self,
        core: &mut DaemonCore,
        candidate: ProjectStore,
        res: humhum_state::ApplyResult,
        call_id: String,
        reset_session: bool,
    ) -> Result<CommandReply, Status> {
        self.commit_with_reply_mode_locked(core, candidate, res, call_id, reset_session, false)
    }

    pub(crate) fn commit_with_reply_mode_locked(
        &self,
        core: &mut DaemonCore,
        candidate: ProjectStore,
        res: humhum_state::ApplyResult,
        call_id: String,
        reset_session: bool,
        desktop_reply: bool,
    ) -> Result<CommandReply, Status> {
        let (plan, assets, routing) = self.prepare_plan(core, &candidate, None)?;
        self.commit_routed_locked(
            core,
            (candidate, res),
            call_id,
            reset_session,
            desktop_reply,
            (plan, assets, routing),
        )
    }

    fn commit_routed_locked(
        &self,
        core: &mut DaemonCore,
        edit: (ProjectStore, humhum_state::ApplyResult),
        call_id: String,
        reset_session: bool,
        desktop_reply: bool,
        (plan, assets, routing): (Arc<CompiledPlan>, Arc<AudioAssetSnapshot>, PreparedRt),
    ) -> Result<CommandReply, Status> {
        let issues = playback_track_issues(&edit.1.state, &routing, &assets);
        let spawn_hydration_gen = routing.spawn_hydration_generation;
        let publication = PlaybackPublication {
            plan: Arc::clone(&plan),
            issues: Some(issues),
            desktop_reply,
            clear_live: None,
        };
        let reply = self.commit_plan_locked(core, edit, call_id, reset_session, publication, || {
            self.audio_swap(plan, assets, routing)
        })?;
        if let Some(generation) = spawn_hydration_gen {
            let service = self.clone();
            let _ = std::thread::Builder::new()
                .name("humhum-vst3-edit-hydrate".into())
                .spawn(move || service.spawn_vst3_hydration(generation));
        }
        self.schedule_vocal(None);
        Ok(reply)
    }

    fn commit_plan_locked(
        &self,
        core: &mut DaemonCore,
        (candidate, res): (ProjectStore, humhum_state::ApplyResult),
        call_id: String,
        reset_session: bool,
        PlaybackPublication { plan, issues, desktop_reply, clear_live }: PlaybackPublication,
        publish: impl FnOnce() -> Result<(), Status>,
    ) -> Result<CommandReply, Status> {
        let branches = candidate.branch_names();
        let can_undo = candidate.can_undo();
        let can_redo = candidate.can_redo();
        let diff_json =
            serde_json::to_string(&res.diffs).map_err(|e| Status::internal(e.to_string()))?;
        let prev_state = core.store.current_state();
        let ui_patch = Arc::new(build_ui_patch(prev_state.as_ref(), res.state.as_ref(), &res.diffs));
        let (state_json, state_patch_json) = if desktop_reply {
            (
                String::new(),
                serde_json::to_string(ui_patch.as_ref())
                    .map_err(|error| Status::internal(error.to_string()))?,
            )
        } else {
            (
                serde_json::to_string(res.state.as_ref())
                    .map_err(|error| Status::internal(error.to_string()))?,
                String::new(),
            )
        };
        let track_issues_json = serde_json::to_string(issues.as_ref().unwrap_or(&core.track_issues))
            .map_err(|error| Status::internal(error.to_string()))?;
        let summary = res
            .diffs
            .first()
            .map(|d| d.summary.clone())
            .unwrap_or_else(|| "State updated".to_string());

        let pdc_samples = plan.pdc_report.total_latency_samples as u64;
        if core.automation_pass.is_some() {
            self.shared.audio.audition_automation(None).map_err(|e|Status::internal(e.to_string()))?;
        }
        publish()?;
        if let Some(clear_cmd) = clear_live {
            let _ = self.shared.audio.set_live_param(clear_cmd);
        }
        if let Some(issues) = issues {
            core.track_issues = issues;
        }
        let full_state = Arc::clone(&res.state);
        self.shared.vst3.set_blob_store(candidate.blobs().clone());
        let scope_changed = reset_session || core.store.active_branch() != candidate.active_branch();
        core.store = candidate;
        if scope_changed {
            core.monitor_gates.clear();
            core.monitor_loop = None;
            let _ = self.shared.audio.send_transport(TransportCommand::SetMonitor {
                session_id:core.project_session,track_id:None,mute:false,solo:false,
            });
        } else {
            let session_id = core.project_session;
            core.monitor_gates.retain(|id,_| {
                if full_state.tracks.iter().any(|t|t.id==*id) {return true;}
                let _ = self.shared.audio.send_transport(TransportCommand::SetMonitor {
                    session_id,track_id:Some(*id),mute:false,solo:false,
                });
                false
            });
        }
        if reset_session {
            self.shared.recording.lock().map_err(|_| Status::internal("recording state poisoned"))?
                .stop_monitoring(&self.shared.audio);
            core.automation_pass=None;
            core.project_session = uuid::Uuid::new_v4();
            core.unsaved_checkpoints.clear();
            core.pending_edit = None;
            core.loop_enabled = false;
            let _ = self.shared.audio.send_transport(TransportCommand::SetLoop {
                enabled: false,
                range: None,
            });
        } else if scope_changed || (core.monitor_loop.is_none() && prev_state.global.loop_region != full_state.global.loop_region) {
            let _ = self.shared.audio.send_transport(TransportCommand::SetLoop {
                enabled: core.loop_enabled,
                range: None,
            });
        }
        core.event_sequence += 1;
        core.current_plan = plan;
        if !reset_session {
            self.record_edit_locked(core, !desktop_reply && !call_id.is_empty())?;
        }

        let base = StateUpdateEvent {
            revision: res.revision,
            active_branch: res.active_branch.clone(),
            branches: branches.clone(),
            diff_json: diff_json.clone(),
            state_json: String::new(),
            can_undo,
            can_redo,
            pdc_samples,
            summary,
            project_version: Some(core.project_version()),
            call_id,
            track_issues_json: track_issues_json.clone(),
            state_patch_json: String::new(),
        };
        let _ = self
            .shared
            .state_tx
            .send(StateNotification::new(base, full_state, ui_patch));

        Ok(CommandReply {
            warnings: Vec::new(),
            revision: res.revision,
            active_branch: res.active_branch,
            branches,
            diff_json,
            state_json,
            can_undo,
            can_redo,
            pdc_samples,
            project_version: Some(core.project_version()),
            track_issues_json,
            state_patch_json,
        })
    }

    fn single_changed_dsp_slot<'a>(
        before_chain: &'a [DspSlot],
        after_chain: &'a [DspSlot],
    ) -> Option<(&'a DspSlot, &'a DspSlot)> {
        if before_chain.len() != after_chain.len() {
            return None;
        }
        let mut changed_slot: Option<(&DspSlot, &DspSlot)> = None;
        for (before_slot, after_slot) in before_chain.iter().zip(after_chain.iter()) {
            if before_slot != after_slot {
                if changed_slot.is_some() {
                    return None;
                }
                changed_slot = Some((before_slot, after_slot));
            }
        }
        changed_slot
    }

    fn prepare_fast_plan_update(
        core: &DaemonCore,
        result: &humhum_state::ApplyResult,
    ) -> Option<(Arc<CompiledPlan>, LiveParamCommand)> {
        let [diff] = result.diffs.as_slice() else { return None; };
        if core.automation_pass.is_some() { return None; }
        let previous = core.store.current_state();
        let next = &result.state;
        if previous.frozen_outputs != next.frozen_outputs || previous.audio_routes != next.audio_routes {
            return None;
        }
        let (mut plan, clear_cmd) = match (diff.kind.as_str(), diff.affected_track_id) {
            ("update_track_mixer", Some(id)) => {
                let before = &previous.tracks.iter().find(|track| track.id == id)?.mixer;
                let after = &next.tracks.iter().find(|track| track.id == id)?.mixer;
                if before.mute != after.mute || before.solo != after.solo || before.output_target != after.output_target {
                    return None;
                }
                let mut plan = (*core.current_plan).clone();
                if !plan.update_track_fader(id, after) { return None; }
                (plan, LiveParamCommand::ClearTrack { track_id: id })
            }
            ("update_master_bus", None) if previous.master.dsp_chain == next.master.dsp_chain => {
                let mut plan = (*core.current_plan).clone();
                if !plan.update_master_fader(next.master.volume_db) { return None; }
                (plan, LiveParamCommand::ClearMaster)
            }
            ("update_master_bus", None)
                if previous.master.volume_db == next.master.volume_db
                    && previous.master.dsp_chain.len() == next.master.dsp_chain.len() =>
            {
                let (before_slot, after_slot) =
                    Self::single_changed_dsp_slot(&previous.master.dsp_chain, &next.master.dsp_chain)?;
                if before_slot.id != after_slot.id || before_slot.enabled != after_slot.enabled {
                    return None;
                }
                let mut plan = (*core.current_plan).clone();
                if !plan.update_native_dsp(after_slot.id, &after_slot.kind) {
                    return None;
                }
                (plan, LiveParamCommand::ClearDsp { node_id: after_slot.id })
            }
            ("update_dsp_slot", track_opt) => {
                let before_chain: &[DspSlot] = match track_opt {
                    Some(id) => &previous.tracks.iter().find(|track| track.id == id)?.dsp_chain,
                    None => &previous.master.dsp_chain,
                };
                let after_chain: &[DspSlot] = match track_opt {
                    Some(id) => &next.tracks.iter().find(|track| track.id == id)?.dsp_chain,
                    None => &next.master.dsp_chain,
                };
                let (before_slot, after_slot) = Self::single_changed_dsp_slot(before_chain, after_chain)?;
                if before_slot.id != after_slot.id || before_slot.enabled != after_slot.enabled {
                    return None;
                }
                let mut plan = (*core.current_plan).clone();
                if !plan.update_native_dsp(after_slot.id, &after_slot.kind) {
                    return None;
                }
                (plan, LiveParamCommand::ClearDsp { node_id: after_slot.id })
            }
            _ => return None,
        };
        plan.revision = result.revision;
        Some((Arc::new(plan), clear_cmd))
    }

    async fn edit_project(
        &self,
        expected: Option<&ProjectVersion>,
        guard: Option<&ProjectGuard>,
        (call_id, desktop_reply): (String, bool),
        opening: Option<ProjectOpening<'_>>,
        require_recording_stopped: bool,
        edit: impl FnOnce(ProjectStore) -> Result<(ProjectStore, humhum_state::ApplyResult), Status>,
    ) -> Result<CommandReply, Status> {
        if let Some(progress) = opening.and_then(|o| o.progress) { progress.report(ProjectLoadStage::WaitingForEngine); }
        let _edit = self.shared.project_edits.lock().await;
        self.edit_locked(expected, guard, (call_id, desktop_reply), opening, require_recording_stopped, edit).await
    }

    // Caller holds project_edits until any associated protection changes are visible.
    async fn edit_locked(
        &self,
        expected: Option<&ProjectVersion>,
        guard: Option<&ProjectGuard>,
        (call_id, desktop_reply): (String, bool),
        opening: Option<ProjectOpening<'_>>,
        require_recording_stopped: bool,
        edit: impl FnOnce(ProjectStore) -> Result<(ProjectStore, humhum_state::ApplyResult), Status>,
    ) -> Result<CommandReply, Status> {
        let opened_path = opening.map(|opening| opening.path);
        let progress = opening.and_then(|opening| opening.progress);
        if opening.is_some(){self.shared.persistence.flush().await.map_err(Status::internal)?;}
        let (store, version) = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            if opening.is_none(){core.paths()?;}
            core.check_guard(guard)?;
            core.check_version(expected)?;
            if require_recording_stopped {
                self.require_recording_stopped()?;
            }
            (core.store.clone(), core.project_version())
        };
        let before=store.current_state();
        let (candidate, result) = edit(store)?;
        if opening.is_none() && !desktop_reply {
            let dir=self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?.paths()?.agent();
            let scope=humhum_state::precision::load(&dir,&version.branch).map_err(Status::failed_precondition)?;
            if scope.editable.is_some() && candidate.active_branch()!=version.branch {
                return Err(Status::failed_precondition("精细编辑已限定当前分支。请用户切换或调整范围。"));
            }
            humhum_state::precision::verify(&scope,&before,&candidate.current_state()).map_err(Status::failed_precondition)?;
        }
        let sample_rate = {
            let mut core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_version(Some(&version))?;
            if result.diffs.is_empty() && opened_path.is_none() {
                let current = Self::build_state_response_locked(&core, desktop_reply)?;
                let (state_json, state_patch_json) = if desktop_reply {
                    let state = core.store.current_state();
                    let patch = StatePatch::FullSnapshot {
                        state: Box::new((*state).clone()),
                    };
                    (
                        String::new(),
                        serde_json::to_string(&patch)
                            .map_err(|error| Status::internal(error.to_string()))?,
                    )
                } else {
                    (current.state_json, String::new())
                };
                return Ok(CommandReply {
                    warnings: Vec::new(),
                    revision: current.revision, active_branch: current.active_branch,
                    branches: current.branches, diff_json: "[]".to_owned(), state_json,
                    can_undo: current.can_undo, can_redo: current.can_redo,
                    pdc_samples: current.pdc_samples, project_version: current.project_version,
                    track_issues_json: current.track_issues_json,
                    state_patch_json,
                });
            }
            if opened_path.is_none() && let Some((plan, clear_live)) = Self::prepare_fast_plan_update(&core, &result) {
                let expected = Arc::clone(&core.current_plan);
                let publication = PlaybackPublication {
                    plan: Arc::clone(&plan),
                    issues: None,
                    desktop_reply,
                    clear_live: Some(clear_live),
                };
                return self.commit_plan_locked(&mut core, (candidate, result), call_id, false, publication, || {
                    self.shared.audio.publish_param_update(&expected, plan)
                        .map_err(|error| Status::failed_precondition(error.to_string()))
                });
            }
            core.current_plan.sample_rate
        };
        let mut state = (*result.state).clone();
        state.global.sample_rate = sample_rate;
        let shared = Arc::clone(&self.shared);
        let plugin_progress = progress.cloned();
        let is_project_open = opening.is_some();
        let mut vst3_options = self.vst3_open_options();
        if !desktop_reply {
            // Non-UI programmatic / MCP callers expect active plugins, bus routes, and automation
            // parameters to be synchronously ready when `load_project` or `execute_command` returns.
            vst3_options.progressive = false;
        }
        let engaged_tracks = if is_project_open {
            std::collections::HashSet::new()
        } else {
            self.shared
                .recording
                .lock()
                .map(|rec| rec.engaged_tracks())
                .unwrap_or_default()
        };
        let candidate_blobs = candidate.blobs().clone();
        let (routing, state) = tokio::task::spawn_blocking(move || {
            shared.vst3.set_blob_store(candidate_blobs);
            let routing = if is_project_open {
                if let Some(progress) = plugin_progress {
                    shared.vst3.prepare_project_open_with_options(
                        &state,
                        vst3_options,
                        &engaged_tracks,
                        Some(&|stage| progress.report(stage)),
                    )?
                } else {
                    shared.vst3.prepare_project_open_with_options(
                        &state,
                        vst3_options,
                        &engaged_tracks,
                        None,
                    )?
                }
            } else {
                shared
                    .vst3
                    .prepare_rt_with_options(&state, None, vst3_options, &engaged_tracks)?
            };
            Ok::<_, String>((routing, state))
        }).await.map_err(|error| Status::internal(error.to_string()))?
            .map_err(|error| Status::internal(format!("vst3 sync failed: {error}")))?;
        let mut core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
        core.check_version(Some(&version))?;
        if core.current_plan.sample_rate != sample_rate {
            return Err(Status::aborted("sample rate changed while preparing the project"));
        }
        if require_recording_stopped {
            self.require_recording_stopped()?;
        }
        let (plan, assets) = self.compile_playback(&mut core, &state, result.revision, &routing, opening)?;
        if let Some(progress) = progress { progress.report(ProjectLoadStage::ActivatingProject); }
        let reply = self.commit_routed_locked(&mut core, (candidate, result), call_id, opened_path.is_some(), desktop_reply, (plan, assets, routing))?;
        self.shared.recording.lock().map_err(|_| Status::internal("recording state poisoned"))?.refresh_monitor(&core, &self.shared.audio);
        if let Some(path) = opened_path {
            core.project_path = Some(PathBuf::from(path));
            core.lab_lease=opening.and_then(|o|o.lease.cloned());
            core.startup_error=None;
            self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.set_last_project_path(path).map_err(|e|Status::internal(e.to_string()))?;
        }
        Ok(reply)
    }

    async fn activate_project(
        &self,
        opening: ProjectOpening<'_>,
        loaded: ProjectStore,
        expected: Option<&ProjectVersion>,
        guard: Option<&ProjectGuard>,
        desktop: bool,
    ) -> Result<ProjectStateResponse, Status> {
        let state_snapshot = Arc::clone(&loaded.current_state());
        let reply = self.edit_project(expected, guard, (String::new(), desktop), Some(opening), true, |_| {
            let res = humhum_state::ApplyResult {
                revision: loaded.revision(),
                active_branch: loaded.active_branch().to_string(),
                diffs: vec![humhum_schema::StateDiffEvent {
                    kind: "load_project".into(),
                    summary: format!("Loaded project from {}", opening.path),
                    affected_track_id: None,
                    affected_clip_id: None,
                }],
                state: loaded.current_state(),
            };
            Ok((loaded, res))
        }).await?;
        let state_json = if desktop {
            serde_json::to_string(state_snapshot.as_ref())
                .map_err(|error| Status::internal(error.to_string()))?
        } else {
            reply.state_json
        };
        Ok(ProjectStateResponse {
            revision: reply.revision,
            active_branch: reply.active_branch,
            branches: reply.branches,
            state_json,
            can_undo: reply.can_undo,
            can_redo: reply.can_redo,
            pdc_samples: reply.pdc_samples,
            project_version: reply.project_version,
            track_issues_json: reply.track_issues_json,
        })
    }
}

fn decode_adapter_request<T: serde::de::DeserializeOwned>(
    request: Request<Vst3AdapterRequest>,
) -> Result<T, Status> {
    serde_json::from_str(&request.into_inner().request_json)
        .map_err(|error| Status::invalid_argument(error.to_string()))
}

fn encode_adapter_reply<T: serde::Serialize>(
    value: &T,
) -> Result<Response<Vst3AdapterReply>, Status> {
    let reply_json =
        serde_json::to_string(value).map_err(|error| Status::internal(error.to_string()))?;
    Ok(Response::new(Vst3AdapterReply { reply_json }))
}

#[tonic::async_trait]
impl HumhumService for HumhumGrpcService {
    type LoadProjectWithProgressStream = tokio_stream::wrappers::UnboundedReceiverStream<Result<ProjectLoadUpdate, Status>>;
    type SubscribeStateStream =
        Pin<Box<dyn Stream<Item = Result<StateUpdateEvent, Status>> + Send + 'static>>;
    type SubscribeTelemetryStream =
        Pin<Box<dyn Stream<Item = Result<TelemetryFrame, Status>> + Send + 'static>>;

    async fn get_daemon_info(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<DaemonInfo>, Status> {
        let state = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?.store.current_state();
        let skipped_plugins = self.shared.vst3.skipped_labels(&state).map_err(Status::internal)?;
        let data_root=self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.active_dir().display().to_string();
        Ok(Response::new(DaemonInfo {
            data_root,
            app_root:self.shared.app_root.display().to_string(),
            skipped_plugins,
            version: env!("CARGO_PKG_VERSION").to_string(),
            pid: std::process::id(),
            addr: self.shared.addr.clone(),
            audio_device: self
                .shared
                .audio
                .audio_device_name()
                .unwrap_or_else(|| "Headless".into()),
            headless: self.shared.audio.is_headless(),
            sample_rate: self.shared.audio.sample_rate(),
            buffer_frames: self.shared.audio.buffer_frames(),
        }))
    }

    async fn list_audio_devices(&self, request: Request<DeviceRequest>) -> Result<Response<DeviceReply>, Status> {
        let backend: AudioBackend = serde_json::from_str(&request.into_inner().backend_json)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let catalog = tokio::task::spawn_blocking(move || humhum_audio::device::catalog(backend))
            .await.map_err(|error| Status::internal(error.to_string()))?.map_err(Status::failed_precondition)?;
        #[cfg(windows)]
        let catalog = if backend == AudioBackend::Asio && let Some(name) = self.shared.audio.audio_device_name() {
            let mut catalog = catalog;
            if let Some(endpoint) = self.shared.audio.asio_capture() && let Some(input) = catalog.inputs.iter_mut().find(|device| device.name == name) {
                input.channels = Some(endpoint.channels());
            }
            if let Some(output) = catalog.outputs.iter_mut().find(|device| device.name == name) {
                output.channels = Some(self.shared.audio.output_channels() as u16);
            }
            catalog
        } else { catalog };
        let catalog_json = serde_json::to_string(&catalog).map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(DeviceReply { catalog_json }))
    }

    async fn control_recording(&self, request: Request<MediaRequest>) -> Result<Response<RecordingReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let req = request.into_inner();
        let action: RecordCommand = serde_json::from_str(&req.request_json).map_err(|error| Status::invalid_argument(error.to_string()))?;
        let service = self.clone();
        let status = tokio::task::spawn_blocking(move || service.apply_record_command(action, req.expected_version.as_ref(), guard.as_ref(), req.call_id))
            .await.map_err(|error| Status::internal(error.to_string()))??;
        let status_json = serde_json::to_string(&status).map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(RecordingReply { status_json }))
    }

    async fn get_project_state(
        &self,
        request: Request<Empty>,
    ) -> Result<Response<ProjectStateResponse>, Status> {
        let desktop = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let core = self
            .shared
            .core
            .lock()
            .map_err(|_| Status::internal("daemon state poisoned"))?;
        core.paths()?;
        core.check_guard(guard.as_ref())?;
        Ok(Response::new(Self::build_state_response_locked(&core, desktop)?))
    }

    async fn project_receipt(&self,request:Request<MediaRequest>)->Result<Response<humhum_api::pb::JsonReply>,Status> {
        crate::edit_planning::project_receipt(self,request).await
    }

    async fn plan_edits(&self,request:Request<MediaRequest>)->Result<Response<humhum_api::pb::EditPlanReply>,Status> {
        self.require_project()?;
        let guard=project_guard(&request)?;
        let steps=serde_json::from_str::<Vec<humhum_schema::edits::EditStep>>(&request.into_inner().request_json)
            .map_err(|err|Status::invalid_argument(err.to_string()))?;
        let (state, profiles, version) = {
            let core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            let profiles=if steps.iter().any(|s|s.tool==humhum_schema::edits::EditTool::SetTrackProfile) {
                core.profiles.values().cloned().collect()
            } else { Vec::new() };
            (core.store.current_state(),profiles,core.project_version())
        };
        let mut state=(*state).clone();
        let mut host=crate::edit_planning::Services {grpc:self,version:&version};
        let planned=humhum_edit::plan_group(&mut host,&mut state,&profiles,steps,|_|async {
            Err("reference evidence requires a desktop session".into())
        }).await.map_err(Status::invalid_argument)?;
        Ok(Response::new(humhum_api::pb::EditPlanReply {project_version:Some(version),
            plan_json:serde_json::to_string(&planned).map_err(|err|Status::internal(err.to_string()))?}))
    }

    async fn commit_edit_receipt(&self,request:Request<CommandRequest>)->Result<Response<CommandPreview>,Status> {
        self.require_project()?;
        if request.get_ref().expected_version.is_none() { return Err(Status::invalid_argument("edit receipt requires a planned version")); }
        let reply=self.execute_command(request).await?.into_inner();
        Ok(Response::new(CommandPreview {project_version:reply.project_version,diff_json:reply.diff_json,review_json:String::new()}))
    }

    async fn query_project(&self, request: Request<MediaRequest>) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        let guard = project_guard(&request)?;
        let query = serde_json::from_str(&request.into_inner().request_json).map_err(|err| Status::invalid_argument(err.to_string()))?;
        if matches!(&query, humhum_schema::query::ProjectQuery::GetTrack(args) if args.include_monitor_path) {
            let shared = Arc::clone(&self.shared);
            let _ = tokio::task::spawn_blocking(move || {
                shared
                    .vst3
                    .wait_for_active_hydration(std::time::Duration::from_secs(90));
                if shared.vst3.take_needs_plan_refresh() {
                    HumhumGrpcService { shared }.publish_hydrated_vst3_step();
                }
            })
            .await;
        }
        let snapshot = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.paths()?;
            core.check_guard(guard.as_ref())?;
            let mut snapshot = crate::project_query::Snapshot::from_core(&core, self.shared.audio.output_channels(), &query);
            if matches!(&query, humhum_schema::query::ProjectQuery::GetTrack(args) if args.include_monitor_path) {
                snapshot.monitor_plugins = self.shared.vst3.monitor_stats().map_err(Status::internal)?;
            }
            snapshot
        };
        let result_json = tokio::task::spawn_blocking(move || snapshot.query(query))
            .await.map_err(|err| Status::internal(err.to_string()))??;
        Ok(Response::new(humhum_api::pb::JsonReply { result_json }))
    }

    async fn get_agent_status(&self, _request: Request<Empty>) -> Result<Response<AgentStatus>, Status> {
        let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
        core.paths()?;
        Ok(Response::new(AgentStatus {
            version: Some(core.project_version()),
            playing: core.is_playing,
            loop_enabled: core.loop_enabled,
            beat: core.playhead_beat,
            transport_generation: core.transport_generation,
            metronome_enabled: core.metronome_enabled,
        }))
    }

    async fn automation_gesture(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let msg = request.into_inner();
        let action = serde_json::from_str(&msg.request_json)
            .map_err(|e| Status::invalid_argument(format!("{e}")))?;
        let mut core = self
            .shared
            .core
            .lock()
            .map_err(|_| Status::internal("daemon state poisoned"))?;
        core.check_guard(guard.as_ref())?;
        core.check_version(msg.expected_version.as_ref())?;
        let result = self.gesture_locked(&mut core, action, msg.call_id)?;
        Ok(Response::new(humhum_api::pb::JsonReply {
            result_json: result.to_string(),
        }))
    }

    async fn freeze_track(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        self.require_project()?;
        use humhum_schema::freeze::FreezeOperation;
        let guard = project_guard(&request)?;
        let msg = request.into_inner();
        let action = serde_json::from_str(&msg.request_json)
            .map_err(|e| Status::invalid_argument(format!("{e}")))?;
        let (id, selection, freeze) = match action {
            FreezeOperation::Freeze { track_id, outputs } => (track_id, outputs, Some(true)),
            FreezeOperation::Thaw { track_id, outputs } => (track_id, outputs, Some(false)),
            FreezeOperation::Status { track_id } => (track_id, None, None),
        };
        let (state, profiles, version,paths) = {
            let core = self
                .shared
                .core
                .lock()
                .map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(msg.expected_version.as_ref())?;
            (
                core.store.current_state(),
                core.profiles.clone(),
                core.project_version(),core.paths()?,
            )
        };
        let track = state
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Status::not_found("track not found"))?;
        let routed = state.routed_freeze_ports(track);
        let mut ports: Vec<_> = state
            .frozen_outputs
            .iter()
            .filter(|p| p.track_id == id)
            .cloned()
            .collect();
        let mut current_version = version.clone();
        if let Some(freeze) = freeze {
            let mut indices = selection.unwrap_or_else(|| {
                if freeze {
                    routed.clone()
                } else {
                    ports.iter().map(|p| p.port()).collect()
                }
            });
            indices.sort_unstable();
            if indices.is_empty()
                || indices.windows(2).any(|p| p[0] == p[1])
                || indices.iter().any(|index| {
                    if freeze {
                        !routed.contains(index)
                    } else {
                        !ports.iter().any(|p| p.port() == *index)
                    }
                })
            {
                return Err(Status::invalid_argument(
                    "select distinct routed outputs to freeze or existing frozen outputs to thaw",
                ));
            }
            ports.retain(|p| !indices.contains(&p.port()));
            let staged = if freeze {
                let shared = Arc::clone(&self.shared);
                let revision = version.revision;
                let (directory, new_ports) = tokio::task::spawn_blocking(move || {
                    crate::freeze::render(&shared, &paths,(*state).clone(), &profiles, revision, id, &indices)
                })
                .await
                .map_err(|e| Status::internal(e.to_string()))?
                .map_err(Status::failed_precondition)?;
                ports.extend(new_ports);
                Some(directory)
            } else {
                None
            };
            ports.sort_by_key(|p| p.port());
            let command = Command::SetFrozenOutputs {
                track_id: id,
                outputs: ports.clone(),
            };
            let reply = self
                .edit_project(
                    Some(&version),
                    guard.as_ref(),
                    (msg.call_id, false),
                    None,
                    false,
                    |mut candidate| {
                        let result = candidate
                            .apply_command(command)
                            .map_err(|e| Status::invalid_argument(e.to_string()))?;
                        Ok((candidate, result))
                    },
                )
                .await?;
            if let Some(directory) = staged {
                directory.keep();
            }
            current_version = reply
                .project_version
                .ok_or_else(|| Status::internal("missing committed version"))?;
        }
        let summary = ports
            .iter()
            .map(|p| {
                serde_json::json!({"bus_index":p.bus_index,"instance_id":p.instance_id,
            "sample_rate":p.sample_rate,"frames":p.frames,"stale":p.stale})
            })
            .collect::<Vec<_>>();
        Ok(Response::new(humhum_api::pb::JsonReply {
            result_json: serde_json::json!({"track_id":id,"ports":summary,
            "routed":routed,"version":current_version,"revision":current_version.revision})
            .to_string(),
        }))
    }

    async fn recover_audio_asset(
        &self,
        request: Request<humhum_api::pb::MediaRequest>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        let args = serde_json::from_str(&request.into_inner().request_json)
            .map_err(|error| Status::invalid_argument(format!("{error}")))?;
        tokio::task::spawn_blocking(move || crate::project_media::recover(args))
            .await
            .map_err(|e| Status::internal(e.to_string()))??;
        Ok(Response::new(humhum_api::pb::JsonReply {
            result_json: r#"{"restored":true}"#.into(),
        }))
    }

    async fn inspect_audio_media(
        &self,
        request: Request<humhum_api::pb::MediaRequest>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        let guard = project_guard(&request)?;
        let args = serde_json::from_str(&request.into_inner().request_json)
            .map_err(|error| Status::invalid_argument(format!("{error}")))?;
        let (project,paths) = {
            let core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            (core.store.current_state(),core.project_path.as_ref().map(|_|core.paths()).transpose()?)
        };
        let report = tokio::task::spawn_blocking(move || crate::project_media::inspect(paths.as_ref(),&project, args))
            .await
            .map_err(|error| Status::internal(error.to_string()))??;
        Ok(Response::new(humhum_api::pb::JsonReply {
            result_json: serde_json::to_string(&report)
                .map_err(|error| Status::internal(error.to_string()))?,
        }))
    }

    async fn get_clip_waveforms(
        &self, request: Request<humhum_api::pb::WaveformRequest>,
    ) -> Result<Response<humhum_api::pb::WaveformReply>, Status> {
        self.require_project()?;
        let request = request.into_inner();
        if request.clip_ids.len() > 64 || !(16..=512).contains(&request.bins) {
            return Err(Status::invalid_argument("waveform requests require up to 64 clips and 16–512 bins"));
        }
        let (jobs, tempo,paths) = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            let state = core.store.current_state();
            let clips = state.all_clips().filter_map(|clip| {
                let humhum_schema::ClipContent::Audio(asset) = &clip.content else { return None; };
                let id = clip.id.to_string();
                request.clip_ids.contains(&id).then(|| (id, clip.start_beat, clip.duration_beats, asset.clone()))
            }).collect::<Vec<_>>();
            (clips, core.current_plan.tempo_map.clone(),core.paths()?)
        };
        let clips = tokio::task::spawn_blocking(move || {
            let bins = request.bins as usize;
            jobs.into_iter().map(|(clip_id, start, duration, asset)| {
                let path=&paths.media_file(&asset.file_path)?;
                let (_,rate,seconds)=humhum_audio::assets::audio_file_info(path)?;
                let total=(seconds*f64::from(rate)).round() as u64;
                let offset=tempo.beat_to_seconds(start)-asset.trim_start_sec;
                let edges=(0..=bins).map(|i| {
                    let beat=start+duration*i as f64/bins as f64;
                    (((tempo.beat_to_seconds(beat)-offset)*f64::from(rate)).max(0.) as u64).min(total)
                }).collect::<Vec<_>>();
                let peaks=humhum_audio::assets::source_peaks(path,&edges)?;
                Ok(humhum_api::pb::WaveformClip {clip_id,peaks})
            }).collect::<Result<Vec<_>,AudioError>>()
        }).await.map_err(|error|Status::internal(error.to_string()))?.map_err(|error|Status::failed_precondition(error.to_string()))?;
        Ok(Response::new(humhum_api::pb::WaveformReply { clips }))
    }

    async fn get_workspace(&self,_:Request<Empty>)->Result<Response<humhum_api::pb::JsonReply>,Status>{
        self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?.workspace()
    }

    async fn update_project_settings(&self,request:Request<MediaRequest>)->Result<Response<humhum_api::pb::JsonReply>,Status>{
        let update=serde_json::from_str(&request.into_inner().request_json).map_err(|e|Status::invalid_argument(e.to_string()))?;
        self.change_preferences(update).await
    }

    async fn close_project(&self,request:Request<Empty>)->Result<Response<humhum_api::pb::JsonReply>,Status>{
        let guard=project_guard(&request)?;
        let _edit=self.shared.project_edits.lock().await;
        self.shared.persistence.flush().await.map_err(Status::internal)?;
        let mut core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
        core.check_guard(guard.as_ref())?;
        self.require_recording_stopped()?;
        let empty=ProjectStore::new(ProjectState::new(""));
        let result=humhum_state::ApplyResult{revision:empty.revision(),active_branch:empty.active_branch().into(),
            state:empty.current_state(),diffs:vec![humhum_schema::StateDiffEvent{kind:"close_project".into(),summary:"Closed project".into(),
            affected_track_id:None,affected_clip_id:None}]};
        self.commit_and_broadcast_locked(&mut core,empty,result,String::new(),true)?;
        core.project_path=None;
        core.lab_lease=None;
        core.startup_error=None;
        self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.set_last_project_path("").map_err(|e|Status::internal(e.to_string()))?;
        core.workspace()
    }

    async fn new_project(
        &self,
        request: Request<ProjectNameRequest>,
    ) -> Result<Response<ProjectStateResponse>, Status> {
        self.create_project(request, None).await
    }

    async fn import_media(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<CommandReply>, Status> {
        self.require_project()?;
        let desktop = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let mut args: humhum_schema::media::ImportMediaArgs = serde_json::from_str(&request.request_json)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let (state, version,paths) = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(request.expected_version.as_ref())?;
            (core.store.current_state(),core.project_version(),core.paths()?)
        };
        args.start_beat = humhum_schema::numeric::Domain::Beat
            .normalize(args.start_beat)
            .map_err(Status::invalid_argument)?;
        if let Some(g) = &args.generated
            && (guard.is_none() || !args.scope.is_project()
                || args.paths != [format!("agent/audio/{}/audio.wav", g.generation.artifact_id)])
        {
            return Err(Status::invalid_argument("generated music requires one bound project artifact"));
        }
        for file in &mut args.paths {
            *file=self.input_file(file,args.scope,Some(&paths))?;
        }
        let dir=paths.media();
        let mut media = tokio::task::spawn_blocking(move || {
            crate::media_import::prepare_import(&args, &state, Path::new(&dir))
        }).await.map_err(|error| Status::internal(error.to_string()))??;
        let mut core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
        core.check_version(Some(&version))?;
        let mut candidate = core.store.clone();
        let result = candidate
            .apply_media_capture(Command::Batch {
                commands: std::mem::take(&mut media.commands),
            })
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let mut reply = self.commit_with_reply_mode_locked(&mut core, candidate, result, request.call_id, false, desktop)?;
        reply.warnings = std::mem::take(&mut media.warnings);
        media.keep_files();
        Ok(Response::new(reply))
    }

    async fn preview_command(
        &self,
        request: Request<CommandRequest>,
    ) -> Result<Response<CommandPreview>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let humhum_schema::numeric::EditInput(command) = serde_json::from_str(&request.command_json)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let mut command=command;
        let mut files=crate::project_media::StagedAudio::default();
        crate::project_media::prepare_command(&mut command,&self.require_project()?,&mut files,guard.is_none())?;
        let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
        core.check_guard(guard.as_ref())?;
        core.check_version(request.expected_version.as_ref())?;
        let (candidate, mut diffs) = core.store.preview_command(command)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let before = core.store.current_state();
        let project_version = Some(core.project_version());
        drop(core);
        let review_json = if request.approval_review {
            serde_json::to_string(&humhum_state::precision::review(&before, &candidate))
                .map_err(|error| Status::internal(error.to_string()))?
        } else {
            if let Some(first) = diffs.first_mut() {
                let impact = humhum_state::precision::impact(&before, &candidate);
                first.summary = format!("{} · {}", first.summary, impact.description());
            }
            String::new()
        };
        let diff_json = serde_json::to_string(&diffs)
            .map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(CommandPreview {
            project_version,
            diff_json,
            review_json,
        }))
    }

    async fn execute_command(
        &self,
        request: Request<CommandRequest>,
    ) -> Result<Response<CommandReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let desktop_reply = is_desktop_client(&request);
        let request = request.into_inner();
        let humhum_schema::numeric::EditInput(cmd) = serde_json::from_str(&request.command_json)
            .map_err(|e| Status::invalid_argument(format!("invalid command_json: {e}")))?;
        let mut cmd=cmd;
        let (paths,version)={
            let core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(request.expected_version.as_ref())?;
            (core.paths()?,core.project_version())
        };
        let mut files=crate::project_media::StagedAudio::default();
        crate::project_media::prepare_command(&mut cmd,&paths,&mut files,guard.is_none())?;
        let reply = self.edit_project(Some(&version), guard.as_ref(), (request.call_id, desktop_reply), None, false, |mut candidate| {
            let res = candidate
                .apply_command(cmd)
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            Ok((candidate, res))
        }).await?;
        files.keep();
        Ok(Response::new(reply))
    }

    async fn undo(&self, request: Request<Empty>) -> Result<Response<CommandReply>, Status> {
        self.require_project()?;
        let desktop_reply = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let call_id = guard.as_ref().map(|guard| guard.call_id.clone()).unwrap_or_default();
        let reply = self.edit_project(None, guard.as_ref(), (call_id, desktop_reply), None, false, |mut candidate| {
            let res = candidate
                .undo()
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
            Ok((candidate, res))
        }).await?;
        Ok(Response::new(reply))
    }

    async fn redo(&self, request: Request<Empty>) -> Result<Response<CommandReply>, Status> {
        self.require_project()?;
        let desktop_reply = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let call_id = guard.as_ref().map(|guard| guard.call_id.clone()).unwrap_or_default();
        let reply = self.edit_project(None, guard.as_ref(), (call_id, desktop_reply), None, false, |mut candidate| {
            let res = candidate
                .redo()
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
            Ok((candidate, res))
        }).await?;
        Ok(Response::new(reply))
    }

    async fn manage_branch(
        &self,
        request: Request<BranchRequest>,
    ) -> Result<Response<BranchReply>, Status> {
        self.require_project()?;
        let desktop_reply = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let cmd: BranchCommand = serde_json::from_str(&request.into_inner().branch_command_json)
            .map_err(|e| Status::invalid_argument(format!("invalid branch_command_json: {e}")))?;

        let call_id = guard.as_ref().map(|guard| guard.call_id.clone()).unwrap_or_default();
        let r = self.edit_project(None, guard.as_ref(), (call_id, desktop_reply), None, true, |mut candidate| {
            let res = candidate
                .apply_branch_command(cmd)
                .map_err(|e| match &e {
                    StateError::MergeConflict { .. } => Status::failed_precondition(e.to_string()),
                    _ => Status::invalid_argument(e.to_string()),
                })?;
            Ok((candidate, res))
        }).await?;

        Ok(Response::new(BranchReply {
            revision: r.revision,
            active_branch: r.active_branch,
            branches: r.branches,
            diff_json: r.diff_json,
            state_json: r.state_json,
            can_undo: r.can_undo,
            can_redo: r.can_redo,
            pdc_samples: r.pdc_samples,
            project_version: r.project_version,
            track_issues_json: r.track_issues_json,
            state_patch_json: r.state_patch_json,
        }))
    }

    async fn project_history(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        self.require_project()?;
        use humhum_schema::history::HistoryOperation;
        use serde_json::json;

        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let operation = serde_json::from_str(&request.request_json)
            .map_err(|error| Status::invalid_argument(format!("invalid history operation: {error}")))?;
        let invalid = |error: StateError| Status::invalid_argument(error.to_string());
        let result = match operation {
            HistoryOperation::Move { args } => {
                let expected = request.expected_version.as_ref().ok_or_else(|| {
                    Status::failed_precondition("inspect and confirm the HEAD move first")
                })?;
                let call_id = guard.as_ref().map(|guard| guard.call_id.clone()).unwrap_or_default();
                let reply = self.edit_project(Some(expected), guard.as_ref(), (call_id, false), None, true, |mut candidate| {
                    let result = candidate.move_head(&args.target).map_err(invalid)?;
                    Ok((candidate, result))
                }).await?;
                json!({
                    "active_branch": reply.active_branch, "revision": reply.revision,
                    "committed_version": reply.project_version,
                    "moved": reply.project_version.as_ref().is_some_and(|version| version.head_commit != expected.head_commit),
                })
            }
            HistoryOperation::Checkpoint { args } => {
                let _edit = self.shared.project_edits.lock().await;
                let persist = args.persist;
                let (checkpoint, pending) = {
                    let mut core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
                    core.check_guard(guard.as_ref())?;
                    core.check_version(request.expected_version.as_ref())?;
                    let existed = core.store.has_checkpoint(args.name.trim());
                    let checkpoint = core.store.create_checkpoint(args).map_err(invalid)?;
                    if !existed { core.unsaved_checkpoints.insert(checkpoint.name.clone()); }
                    let pending = core.unsaved_checkpoints.contains(&checkpoint.name);
                    if persist && pending {
                        self.enqueue_save_locked(&core)?;
                    }
                    (checkpoint, pending)
                };
                if persist && pending {
                    self.shared.persistence.flush().await.map_err(Status::internal)?;
                }
                json!({ "persisted": persist || !pending, "checkpoint": checkpoint })
            }
            other => {
                let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
                core.check_guard(guard.as_ref())?;
                core.check_version(request.expected_version.as_ref())?;
                match other {
                    HistoryOperation::List { args } if args.view == humhum_schema::history::HistoryView::Branches => {
                        if args.limit.is_some() || args.cursor.is_some() || args.branch.is_some() {
                            return Err(Status::invalid_argument("branches view takes no graph filters"));
                        }
                        json!({"active_branch": core.store.active_branch(), "branches": core.store.branch_heads()})
                    }
                    HistoryOperation::List { args } => json!(core.store.history(args).map_err(invalid)?),
                    HistoryOperation::Compare { args } => json!(core.store.compare_versions(args).map_err(invalid)?),
                    HistoryOperation::InspectMove { args } => json!({
                        "movement": core.store.inspect_head_move(&args.target).map_err(invalid)?,
                        "version": core.project_version(),
                    }),
                    HistoryOperation::Move { .. } | HistoryOperation::Checkpoint { .. } => unreachable!(),
                }
            }
        };
        Ok(Response::new(humhum_api::pb::JsonReply { result_json: result.to_string() }))
    }

    async fn flush_project_saves(
        &self, request: Request<Empty>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        let guard = project_guard(&request)?;
        self.shared.persistence.flush().await.map_err(Status::internal)?;
        let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
        core.check_guard(guard.as_ref())?;
        let status = humhum_schema::settings::ProjectSaveStatus {
            instance_id: core.project_session.to_string(),
            sequence: core.event_sequence,
            dirty: core.is_dirty(),
        };
        Ok(Response::new(humhum_api::pb::JsonReply {
            result_json: serde_json::to_string(&status).map_err(|e| Status::internal(e.to_string()))?,
        }))
    }

    async fn save_project(
        &self,
        request: Request<humhum_api::pb::SaveProjectRequest>,
    ) -> Result<Response<StatusReply>, Status> {
        let guard=project_guard(&request)?;
        let request=request.into_inner();
        let _edit=self.shared.project_edits.lock().await;
        let requested = match request.file_path.as_str() {
            "" => None,
            file if Path::new(file).is_absolute() => Some(PathBuf::from(file)),
            file => Some(self.collection_location(file)?),
        };
        let (store, version, origin, destination) = {
            let core = self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            let origin = core.paths()?;
            let destination = requested.unwrap_or_else(|| origin.root().to_owned());
            let store = if origin.root() == destination {
                self.enqueue_save_locked(&core)?;
                None
            } else {
                Some(core.store.clone())
            };
            (store, core.project_version(), origin, destination)
        };
        let path_str = destination.display().to_string();
        let Some(store) = store else {
            self.shared.persistence.flush().await.map_err(Status::internal)?;
            return Ok(Response::new(StatusReply {
                ok: true,
                message: format!("Saved project directory to {path_str}"),
            }));
        };

        self.shared
            .persistence
            .flush()
            .await
            .map_err(Status::internal)?;
        self.require_recording_stopped()?;
        let rebound=tokio::task::spawn_blocking(move||workspace::publish(&store,&destination,Some((&origin,&request))))
            .await.map_err(|e|Status::internal(e.to_string()))??;
        let retirement = {
            let mut core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_version(Some(&version))?;
            let lease=project_open::lease(Path::new(&path_str)).map_err(|e|Status::failed_precondition(e.to_string()))?;
            let receipt=self.bind_saved_project(&mut core,rebound,Path::new(&path_str))?;
            core.lab_lease=lease;
            core.project_session=uuid::Uuid::new_v4();
            core.pending_edit = None;
            core.project_path = Some(PathBuf::from(&path_str));
            core.unsaved_checkpoints.clear();
            let state=core.store.current_state();
            let event=StateUpdateEvent{
                revision:core.store.revision(), active_branch:core.store.active_branch().into(),
                branches:core.store.branch_names(), diff_json:"[]".into(),
                can_undo:core.store.can_undo(),can_redo:core.store.can_redo(),
                pdc_samples:core.current_plan.pdc_report.total_latency_samples as u64,
                summary:"Saved as new project".into(),project_version:Some(core.project_version()),
                track_issues_json:core.track_issues_json()?,..Default::default()
            };
            let _=self.shared.state_tx.send(StateNotification::new(event,state,Arc::new(StatePatch::RuntimeStatus{plugin_hydration:None})));
            receipt
        };
        self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.set_last_project_path(&path_str).map_err(|e|Status::internal(e.to_string()))?;
        self.schedule_vocal(None);
        let mut message = format!("Saved project directory to {path_str}");
        if let Some(receipt) = retirement {
            // The save and the graph switch already succeeded. A stopped device can still hold a retired reader.
            let release = tokio::task::spawn_blocking(move || receipt.wait(std::time::Duration::from_secs(3))).await;
            match release {
                Ok(Ok(())) => {}
                Ok(Err(error)) => message.push_str(&format!(". Previous media may still be in use: {error}")),
                Err(error) => message.push_str(&format!(". Could not confirm previous media was released: {error}")),
            }
        }
        Ok(Response::new(StatusReply {
            ok: true,
            message,
        }))
    }

    async fn load_project(
        &self,
        request: Request<FilePathRequest>,
    ) -> Result<Response<ProjectStateResponse>, Status> {
        let desktop = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        self.open_project(request.into_inner(), guard, desktop, None).await.map(Response::new)
    }

    async fn load_project_with_progress(
        &self,
        request: Request<FilePathRequest>,
    ) -> Result<Response<Self::LoadProjectWithProgressStream>, Status> {
        let desktop = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let service = self.clone();
        let (sender, receiver) = mpsc::unbounded_channel();
        let progress = ProjectLoadReporter::new(sender.clone());
        tokio::spawn(async move {
            let result = service.open_project(request, guard, desktop, Some(progress)).await.map(|project| ProjectLoadUpdate {
                update: Some(project_load_update::Update::Project(project)),
            });
            let _ = sender.send(result);
        });
        Ok(Response::new(tokio_stream::wrappers::UnboundedReceiverStream::new(receiver)))
    }

    async fn daw_project_operation(&self, request: Request<MediaRequest>) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        use humhum_schema::dawproject::{DawProjectOperation, DawProjectReceipt};
        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let action = serde_json::from_str(&request.request_json).map_err(crate::dawproject::invalid)?;
        let (version, project) = {
            let core = self.shared.core.lock().map_err(crate::dawproject::internal)?;
            if !matches!(action, DawProjectOperation::DiscardImport { .. }) {
                core.check_guard(guard.as_ref())?;
                core.check_version(request.expected_version.as_ref())?;
            }
            (core.project_version(), core.store.current_state())
        };
        let receipt = match action {
            DawProjectOperation::Preflight { source_path,scope } => {
                let paths={
                    let core=self.shared.core.lock().map_err(crate::dawproject::internal)?;
                    core.check_version(Some(&version))?;
                    core.project_path.as_ref().map(|_|core.paths()).transpose()?
                };
                let source_path=self.input_file(&source_path,scope,paths.as_ref())?;
                let catalog = self.shared.vst3.list_plugins();
                let temp=self.shared.config.lock().map_err(crate::dawproject::internal)?.locations().temp();
                let prepared = tokio::task::spawn_blocking(move || crate::dawproject::preflight(Path::new(&source_path), &catalog,&temp))
                    .await.map_err(crate::dawproject::internal)??;
                let id = uuid::Uuid::new_v4();
                let receipt = DawProjectReceipt { preparation_id: Some(id), report: prepared.report.clone(), ..Default::default() };
                let mut pending = self.shared.dawproject_imports.lock().map_err(crate::dawproject::internal)?;
                pending.retain(|_, (prior, _)| prior == &version);
                if pending.len() >= 4 {
                    return Err(Status::resource_exhausted("Close an existing DAWproject preflight before opening another"));
                }
                pending.insert(id, (version, prepared));
                receipt
            }
            DawProjectOperation::DiscardImport { preparation_id } => {
                let mut pending = self.shared.dawproject_imports.lock().map_err(crate::dawproject::internal)?;
                pending.remove(&preparation_id);
                DawProjectReceipt::default()
            }
            DawProjectOperation::ConfirmImport { preparation_id, destination_path } => {
                let destination_path=if Path::new(&destination_path).is_absolute(){destination_path}
                    else {self.collection_location(&destination_path)?.display().to_string()};
                self.require_recording_stopped()?;
                let (original, prepared) = {
                    let mut pending = self.shared.dawproject_imports.lock().map_err(crate::dawproject::internal)?;
                    if pending.get(&preparation_id).is_some_and(|(original, _)| original != &version) {
                        return Err(Status::failed_precondition("Project changed after DAWproject preflight; review the import again"));
                    }
                    pending.remove(&preparation_id).ok_or_else(|| Status::not_found("DAWproject preflight has expired"))?
                };
                let destination = destination_path.clone();
                let (prepared, result) = tokio::task::spawn_blocking(move || {
                    let result = prepared.publish(Path::new(&destination));
                    (prepared, result)
                }).await.map_err(crate::dawproject::internal)?;
                let path = match result {
                    Ok(path) => path,
                    Err(error) => {
                        self.shared.dawproject_imports.lock().map_err(crate::dawproject::internal)?
                            .insert(preparation_id, (original, prepared));
                        return Err(error);
                    }
                };
                let path = path.to_string_lossy().into_owned();
                let opened = path.clone();
                let loaded = tokio::task::spawn_blocking(move || ProjectStore::load_from_dir(Path::new(&opened)))
                    .await.map_err(crate::dawproject::internal)?.map_err(crate::dawproject::invalid)?;
                let lease=project_open::lease(Path::new(&path)).map_err(|e|Status::failed_precondition(e.to_string()))?;
                self.activate_project(ProjectOpening { path: &path, progress: None, lease:lease.as_ref() }, loaded, Some(&original), guard.as_ref(), false).await.map_err(|error| {
                    Status::new(error.code(), format!("Imported project saved at {path}; opening failed: {}", error.message()))
                })?;
                DawProjectReceipt { destination_path: Some(path), report: prepared.report, ..Default::default() }
            }
            DawProjectOperation::Export { .. } | DawProjectOperation::VerifyExport => {
                let (batch,blobs,paths) = {
                    let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
                    core.check_version(Some(&version))?;
                    let batch=match &action {
                        DawProjectOperation::Export{destination_path}=>Some(core.prepare_export(destination_path,"dawproject")?),
                        _=>None,
                    };
                    (batch,core.store.blobs().clone(),core.paths()?)
                };
                let shared = Arc::clone(&self.shared);
                tokio::task::spawn_blocking(move || {
                    let mut project = crate::project_media::prepared(&project, &paths)?;
                    shared.vst3.resolve_interchange_devices(&mut project);
                    let scratch=paths.temp();
                    let temp;
                    let destination=if let Some(b)=&batch { PathBuf::from(b.destination()) } else {
                        temp=humhum_paths::scratch(&scratch).map_err(crate::dawproject::internal)?;
                        temp.path().join("test.dawproject")
                    };
                    let report = crate::dawproject::export(&project, &blobs, &destination,&scratch)?;
                    let destination_path=if let Some(b)=batch {
                        let file=b.receipt(&b.destination())?;
                        b.publish()?;
                        Some(file)
                    } else {None};
                    Ok::<_,Status>(DawProjectReceipt { destination_path, report, ..Default::default() })
                }).await.map_err(crate::dawproject::internal)??
            }
            DawProjectOperation::ReconnectVst3 { instance_id, installation_id } => {
                let installation = self.shared.vst3.list_plugins().into_iter()
                    .find(|plugin| plugin.installation_id.as_deref() == Some(installation_id.as_str()))
                    .ok_or_else(|| Status::not_found("VST3 installation not found; scan local plug-ins first"))?;
                let command = crate::dawproject::reconnect_plugin(&project, instance_id, &installation)?;
                self.edit_project(Some(&version), guard.as_ref(), (request.call_id, false), None, false, |mut candidate| {
                    let result = candidate.apply_command(command).map_err(crate::dawproject::invalid)?;
                    Ok((candidate, result))
                }).await?;
                DawProjectReceipt::default()
            }
        };
        let result_json = serde_json::to_string(&receipt).map_err(crate::dawproject::internal)?;
        Ok(Response::new(humhum_api::pb::JsonReply { result_json }))
    }

    async fn list_profiles(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<ProfilesReply>, Status> {
        let core = self
            .shared
            .core
            .lock()
            .map_err(|_| Status::internal("daemon state poisoned"))?;
        let mut profiles: Vec<_> = core.profiles.values().cloned().collect();
        profiles.sort_by(|a, b| a.id.cmp(&b.id));
        let profiles_json =
            serde_json::to_string(&profiles).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(ProfilesReply { profiles_json }))
    }

    async fn control_transport(
        &self,
        request: Request<TransportRequest>,
    ) -> Result<Response<TransportReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let cmd: TransportCommand =
            serde_json::from_str(&request.into_inner().transport_command_json)
                .map_err(|e| Status::invalid_argument(format!("invalid transport command: {e}")))?;

        let recording = self.shared.recording.lock().map_err(|_| Status::internal("recording state poisoned"))?.is_recording();
        if recording && matches!(cmd, TransportCommand::Seek { .. } | TransportCommand::SetLoop { .. }) {
            return Err(Status::failed_precondition("Stop the active recording before moving the transport or changing its loop"));
        }
        let stopped_recording = recording && matches!(cmd, TransportCommand::Stop | TransportCommand::Pause);
        let recorded = if stopped_recording {
            let service = self.clone();
            let reviewed = guard.clone();
            Some(tokio::task::spawn_blocking(move || {
                let call_id = reviewed.as_ref().map(|guard| guard.call_id.clone()).unwrap_or_default();
                service.apply_record_command(RecordCommand::Stop, None, reviewed.as_ref(), call_id)
            })
                .await.map_err(|error| Status::internal(error.to_string()))??)
        } else {
            None
        };

        let audition_track = match &cmd {
            TransportCommand::AuditionNote { track_id, .. } => Some(*track_id),
            _ => None,
        };
        let reply = {
            let mut core = self
                .shared
                .core
                .lock()
                .map_err(|_| Status::internal("daemon state poisoned"))?;
            if stopped_recording {
                if let Some(guard) = guard.as_ref() {
                    core.check_binding(guard)?;
                }
            } else {
                core.check_guard(guard.as_ref())?;
            }
            if let TransportCommand::SetMonitor { session_id, track_id, mute, solo } = cmd {
                if session_id != core.project_session {return Err(Status::failed_precondition("工程已切换"));}
                if let Some(id)=track_id {
                    let st=core.store.current_state();
                    let track=st.tracks.iter().find(|t|t.id==id).ok_or_else(||Status::not_found("轨道已删除"))?;
                    if solo && (mute || track.kind==humhum_schema::TrackKind::Bus) {
                        return Err(Status::invalid_argument("临时独奏只能用于非静音的音源或音频轨"));
                    }
                    if (mute || solo) && core.monitor_gates.len()>=32 && !core.monitor_gates.contains_key(&id) {
                        return Err(Status::resource_exhausted("最多同时设置 32 个临时监听开关"));
                    }
                }
            }
            let end_pass = matches!(cmd,TransportCommand::Stop|TransportCommand::Pause)
                || (matches!(cmd,TransportCommand::Seek {..}) && core.is_playing);
            let automation_error = if end_pass && core.automation_pass.is_some() {
                self.finish_automation(&mut core,true,String::new()).err()
            } else { None };
            if matches!(cmd,TransportCommand::Play) && !recording {
                if core.loop_enabled
                    && let Some(r) = core.monitor_loop.or(core.store.current_state().global.loop_region)
                    && (core.playhead_beat < r.start_beat || core.playhead_beat >= r.end_beat)
                {
                    core.playhead_beat = r.start_beat;
                    self.shared.audio.send_transport(TransportCommand::Seek { beat: r.start_beat })
                        .map_err(|e| Status::internal(e.to_string()))?;
                } else if !core.loop_enabled && core.playhead_beat >= core.current_plan.playback_end_beats {
                    core.playhead_beat = 0.0;
                    self.shared.audio.send_transport(TransportCommand::Seek { beat: 0.0 })
                        .map_err(|e| Status::internal(e.to_string()))?;
                }
            }
            if matches!(cmd,TransportCommand::Play) {
                let beat=core.playhead_beat;
                if let Some(pass)=core.automation_pass.as_mut() {
                    pass.start_playback(beat);
                    self.shared.audio.audition_automation(pass.live()).map_err(|e|Status::internal(e.to_string()))?;
                }
            }
            self.shared.audio.send_transport(cmd).map_err(|e| Status::internal(e.to_string()))?;
            if matches!(cmd, TransportCommand::Play | TransportCommand::Pause | TransportCommand::Stop
                | TransportCommand::Seek { .. } | TransportCommand::SetLoop { .. } | TransportCommand::SetMetronome { .. })
            {
                core.transport_generation = core.transport_generation.wrapping_add(1);
            }
            match cmd {
                TransportCommand::Play => core.is_playing = true,
                TransportCommand::Pause => core.is_playing = false,
                TransportCommand::Stop => {
                    core.is_playing = false;
                    core.playhead_beat = 0.0;
                }
                TransportCommand::Seek { beat } => {
                    core.playhead_beat = beat.max(0.0);
                }
                TransportCommand::SetMonitor {track_id,mute,solo,..} => {
                    if let Some(id)=track_id {
                        if mute || solo {core.monitor_gates.insert(id,solo);} else {core.monitor_gates.remove(&id);}
                    } else {core.monitor_gates.clear();}
                }
                TransportCommand::SetLoop { enabled, range } => {
                    core.monitor_loop = range;
                    core.loop_enabled = enabled;
                }
                TransportCommand::AuditionNote { .. } => {}
                TransportCommand::SetMetronome { enabled } => core.metronome_enabled = enabled,
                TransportCommand::Panic | TransportCommand::TestTone { .. } => {}
            }
            if let Some(error)=automation_error { return Err(error); }
            TransportReply {
                is_playing: core.is_playing,
                playhead_beat: core.playhead_beat,
                loop_enabled: core.loop_enabled,
                metronome_enabled: core.metronome_enabled,
                recorded_clip_ids:recorded.as_ref().into_iter().flat_map(|status| status.created_clip_ids.iter().map(ToString::to_string)).collect(),
                recording_ended:stopped_recording,
                committed_version: recorded.and_then(|status|status.committed_version.map(Into::into)),
            }
        };

        if let Some(track_id) = audition_track {
            let service = self.clone();
            tokio::task::spawn_blocking(move || {
                service.wake_dormant_tracks(Some(std::collections::HashSet::from([track_id])));
            });
        }

        Ok(Response::new(reply))
    }

    async fn control_jam(&self, request: Request<TransportRequest>) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        self.require_project()?;
        use humhum_schema::creation::{JamAction,JamRequest};
        let guard=project_guard(&request)?;
        let command:JamRequest=serde_json::from_str(&request.into_inner().transport_command_json)
            .map_err(|e|Status::invalid_argument(e.to_string()))?;
        let state={
            let core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            if !matches!(command.action,JamAction::Stop|JamAction::Read) {
                let exact=guard.as_ref().filter(|g|g.exact).ok_or_else(||Status::invalid_argument("Jam 需要工程版本"))?;
                core.check_guard(Some(exact))?;
                if core.is_playing{return Err(Status::failed_precondition("请暂停走带后开始 Jam"));}
            }
            core.store.current_state()
        };
        let service=Arc::clone(&self.shared);
        let report=tokio::task::spawn_blocking(move||service.audio.control_jam(command,&state.global))
            .await.map_err(|e|Status::internal(e.to_string()))?.map_err(|e|Status::failed_precondition(e.to_string()))?;
        Ok(Response::new(humhum_api::pb::JsonReply{result_json:serde_json::to_string(&report).map_err(|e|Status::internal(e.to_string()))?}))
    }

    async fn control_phrase_audition(
        &self,
        request: Request<TransportRequest>,
    ) -> Result<Response<PhraseAuditionReply>, Status> {
        self.require_project()?;
        let version = project_guard(&request)?;
        let command: PhraseAudition = serde_json::from_str(&request.into_inner().transport_command_json)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let duration_ms = if matches!(&command, PhraseAudition::Start { .. }) {
            let guard = version.filter(|guard| guard.exact).ok_or_else(|| Status::invalid_argument("试听需要图卡的工程版本。"))?;
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(Some(&guard))?;
            if core.is_playing {
                return Err(Status::failed_precondition("请暂停走带后试听乐句。"));
            }
            self.shared.audio.control_phrase(&command, core.playhead_beat)
        } else {
            self.shared.audio.control_phrase(&command, 0.0)
        }.map_err(|error| match error {
            AudioError::InvalidPhrase(message) => Status::invalid_argument(message),
            _ => Status::internal(error.to_string()),
        })?;
        Ok(Response::new(PhraseAuditionReply { duration_ms }))
    }

    async fn set_live_param(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<StatusReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let msg = request.into_inner();
        let humhum_schema::numeric::EditInput(mut cmd) = serde_json::from_str(&msg.request_json)
            .map_err(|error| Status::invalid_argument(format!("invalid live param payload: {error}")))?;
        humhum_schema::numeric::live(&mut cmd).map_err(Status::invalid_argument)?;
        if guard.is_some() || msg.expected_version.is_some() {
            let core = self
                .shared
                .core
                .lock()
                .map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(msg.expected_version.as_ref())?;
        }
        self.shared
            .audio
            .set_live_param(cmd)
            .map_err(|error| Status::failed_precondition(error.to_string()))?;
        Ok(Response::new(StatusReply {
            ok: true,
            message: String::new(),
        }))
    }

    async fn vocal_operation(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<humhum_api::pb::VocalReply>, Status> {
        use humhum_schema::vocal::{VocalAction, VocalBackend, VocalRenderSummary};
        let guard = project_guard(&request)?;
        let msg = request.into_inner();
        let action: VocalAction = serde_json::from_str(&msg.request_json).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let (state,version,paths) = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(msg.expected_version.as_ref())?;
            let state = if let VocalAction::CheckScore { score, preceding } = &action {
                let mut commands = preceding.clone();
                commands.push(Command::SubmitVocalScore(score.clone()));
                let (candidate, _) = core.store.preview_command(Command::Batch { commands })
                    .map_err(|error| Status::invalid_argument(error.to_string()))?;
                Arc::new(candidate)
            } else {
                core.store.current_state()
            };
            (state, core.project_version(),core.paths())
        };
        let mut audio = Vec::new();
        let roots = self.shared.diffsinger_roots();
        let value = if let VocalAction::Status {args}=action {
            let seconds = args.wait_seconds.unwrap_or_default();
            if seconds > 30 {
                return Err(Status::invalid_argument("wait_seconds must be 0..30"));
            }
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(seconds.into());
            let paths = paths?;
            let (mut pending, mut failures) =
                tokio::task::spawn_blocking(move || crate::vocal::entries(&paths, &state, &roots, None))
                    .await
                    .map_err(|e| Status::internal(e.to_string()))?;
            let mut clips = std::collections::BTreeMap::new();
            let mut summary = VocalRenderSummary {
                total: pending.len() + failures.len(),
                failed: failures.len(),
                ..Default::default()
            };
            for f in &failures {
                let key: (humhum_schema::TrackId, humhum_schema::ClipId) =
                    serde_json::from_value(serde_json::json!([f["track_id"], f["clip_id"]]))
                        .map_err(|e| Status::internal(e.to_string()))?;
                let row = clips.entry(key).or_insert_with(VocalRenderSummary::default);
                row.total += 1;
                row.failed += 1;
            }
            for entry in &pending {
                let row = clips.entry((entry.track, entry.clip)).or_default();
                row.total += 1;
                row.pending += 1;
            }
            let mut scheduled = false;
            loop {
                pending.retain(|entry|{
                let Some(status)=self.shared.vocal.progress(entry) else{return true;};
                let row=clips.entry((entry.track,entry.clip)).or_default();
                row.pending-=1;
                if let Err(error)=status{
                    summary.failed+=1;row.failed+=1;
                    failures.push(serde_json::json!({"track_id":entry.track,"clip_id":entry.clip,"phrase_id":entry.id,"error":error}));
                }else{summary.ready+=1;row.ready+=1;}
                false
            });
                {
                    let core = self
                        .shared
                        .core
                        .lock()
                        .map_err(|_| Status::internal("daemon state poisoned"))?;
                    core.check_guard(guard.as_ref())?;
                    core.check_version(Some(&version))?;
                }
                if pending.is_empty() || tokio::time::Instant::now() >= deadline {
                    break;
                }
                if !scheduled {
                    self.schedule_vocal(None);
                    scheduled = true;
                }
                tokio::time::sleep_until(
                    deadline.min(tokio::time::Instant::now() + std::time::Duration::from_millis(200)),
                )
                .await;
            }
            summary.pending = pending.len();
            let clips=clips.into_iter().map(|((track_id,clip_id),counts)|serde_json::json!({"track_id":track_id,"clip_id":clip_id,"summary":counts})).collect::<Vec<_>>();
            serde_json::json!({"version":version,"summary":summary,"clips":clips,"failures":failures,"complete":summary.pending==0&&summary.failed==0})
        } else if matches!(action,VocalAction::ListVoices) {
            let voices=humhum_vocal::diffsinger::list_voices_in_roots(&roots);
            let index=self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?.locations().cache().join("voicebanks.json");
            humhum_paths::write_json(&index,&voices).map_err(|e|Status::internal(e.to_string()))?;
            serde_json::json!({"voices":voices,"version":version})
        } else if let VocalAction::VoiceCatalog { args } = action {
            let catalog = tokio::task::spawn_blocking(move || humhum_vocal::voice_catalog::list(&roots, &args))
                .await.map_err(|error| Status::internal(error.to_string()))?
                .map_err(|error| Status::internal(error.to_string()))?;
            serde_json::json!({"catalog": catalog})
        } else if let VocalAction::CheckScore { score, .. } = action {
            let (track_id, clip_id) = score.destination.ids();
            let track = state.tracks.iter().find(|track| track.id == track_id).ok_or_else(|| Status::not_found("singer track missing"))?;
            let humhum_schema::SoundSource::Vocal(voice) = &track.source else {
                return Err(Status::failed_precondition("track is not a singer track"));
            };
            let clip = track.clips.iter().find(|clip| clip.id == clip_id).ok_or_else(|| Status::not_found("vocal clip missing"))?;
            let mut result = tokio::task::spawn_blocking({
                let voice = voice.clone();
                let clip = clip.clone();
                let global = state.global.clone();
                move || {
                    let phrases = humhum_vocal::score::build_phrases(&global, &clip, &voice)?;
                    if voice.backend != VocalBackend::Diffsinger {
                        return Ok(serde_json::json!({"voice":voice, "checked_syllables":phrases.iter().map(|p| p.request.syllables.len()).sum::<usize>(),
                            "failure_count":0,"failures":[],"check":"score_structure"}));
                    }
                    humhum_vocal::diffsinger::check_score(&roots, &voice, &phrases)
                }
            }).await.map_err(|error| Status::internal(error.to_string()))?.map_err(Status::failed_precondition)?;
            result["version"] = serde_json::json!(version);
            result
        } else if let VocalAction::CheckPronunciation { args } = action {
            if args.voice.backend != VocalBackend::Diffsinger || !(1..=64).contains(&args.units.len())
                || args.units.iter().any(|unit| unit.text.len() > 512 || unit.phonemes.len() > 64
                    || unit.pronunciation.as_ref().is_some_and(|text| text.len() > 512)
                    || unit.phonemes.iter().any(|symbol| symbol.len() > 128))
            {
                return Err(Status::invalid_argument("pronunciation check requires a DiffSinger voice and 1–64 short units"));
            }
            let voice = args.voice.clone();
            let units = tokio::task::spawn_blocking(move || humhum_vocal::diffsinger::check_pronunciation(&roots, args))
                .await.map_err(|err| Status::internal(err.to_string()))?.map_err(Status::failed_precondition)?;
            let failed = units.iter().filter(|unit| unit.error.is_some()).count();
            serde_json::json!({"voice":voice,"units":units,"pronunciation_summary":{"total":units.len(),"failed":failed},"version":version})
        } else {
            let (track_id,clip_id) = match action {
                VocalAction::Traces{track_id,clip_id,..} | VocalAction::Inspect { track_id,clip_id } | VocalAction::Render { track_id,clip_id }
                | VocalAction::ReadAudio { track_id,clip_id,.. } => (track_id,clip_id),
                VocalAction::Status { .. } | VocalAction::ListVoices | VocalAction::VoiceCatalog { .. } | VocalAction::CheckScore { .. } | VocalAction::CheckPronunciation { .. } => unreachable!(),
            };
            let track = state.tracks.iter().find(|t|t.id == track_id).ok_or_else(|| Status::not_found("singer track missing"))?;
            let humhum_schema::SoundSource::Vocal(voice) = &track.source else {
                return Err(Status::failed_precondition("track is not a singer track"));
            };
            let clip = track.clips.iter().find(|c|c.id == clip_id).ok_or_else(|| Status::not_found("vocal clip missing"))?;
            let paths = paths?;
            let (entries, mut statuses) =
                crate::vocal::entries(&paths, &state, &roots, Some((track_id, clip_id)));
            let traces = if let VocalAction::Traces { query, .. } = &action {
                let entry = entries
                    .iter()
                    .find(|e| e.id == query.phrase_id)
                    .ok_or_else(|| Status::failed_precondition("vocal phrase changed"))?;
                Some(
                    self.shared
                        .vocal
                        .traces(entry, query)
                        .map_err(Status::failed_precondition)?,
                )
            } else {
                None
            };
            if matches!(action, VocalAction::Render { .. }) {
                self.shared.vocal.retry(&entries);
                self.schedule_vocal(Some(clip_id));
            }
            if let VocalAction::ReadAudio {
                phrase_id,
                offset_seconds,
                duration_seconds,
                candidate,
                ..
            } = action
            {
                let entry = entries
                    .iter()
                    .find(|p| p.id == phrase_id)
                    .ok_or_else(|| Status::not_found("vocal phrase changed or is missing"))?;
                audio = if let Some(candidate) = candidate {
                    use humhum_schema::vocal::{VocalEdit, VocalEdits};
                    let note_id = candidate.note_id;
                    if !entry.job.request.notes.iter().any(|n| n.id == note_id) {
                        return Err(Status::invalid_argument(
                            "retake start outside requested phrase",
                        ));
                    }
                    let preview = {
                        let core = self
                            .shared
                            .core
                            .lock()
                            .map_err(|_| Status::internal("daemon state poisoned"))?;
                        core.check_guard(guard.as_ref())?;
                        if core.project_version() != version {
                            return Err(Status::aborted("vocal score changed"));
                        }
                        core.store
                            .preview_command(Command::ApplyVocalEdits(VocalEdits {
                                track_id,
                                clip_id,
                                edits: vec![VocalEdit::SetTake {
                                    note_id,
                                    take: candidate.take,
                                }],
                            }))
                            .map_err(|e| Status::invalid_argument(e.to_string()))?
                            .0
                    };
                    let shared = self.shared.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        let (jobs, errors) =
                            crate::vocal::entries(&paths, &preview, &roots, Some((track_id, clip_id)));
                        let job = jobs
                            .into_iter()
                            .find(|j| j.job.request.notes.iter().any(|n| n.id == note_id))
                            .ok_or_else(|| format!("invalid candidate {errors:?}"))?;
                        shared.vocal.render(&shared.app_root, job.clone());
                        if let Some(Err(e)) = shared.vocal.progress(&job) {
                            return Err(e);
                        }
                        shared.vocal.audio(&job, offset_seconds, duration_seconds)
                    })
                    .await
                    .map_err(|e| Status::internal(e.to_string()))?
                    .map_err(Status::failed_precondition)?;
                    let core = self
                        .shared
                        .core
                        .lock()
                        .map_err(|_| Status::internal("daemon state poisoned"))?;
                    core.check_guard(guard.as_ref())?;
                    if core.project_version() != version {
                        return Err(Status::aborted("vocal score changed"));
                    }
                    result
                } else {
                    self.shared
                        .vocal
                        .audio(entry, offset_seconds, duration_seconds)
                        .map_err(Status::failed_precondition)?
                };
            }
            statuses.extend(entries.iter().map(|entry|self.shared.vocal.status(entry)));
            let mut summary = VocalRenderSummary { total: statuses.len(), ..Default::default() };
            for phrase in &statuses {
                match phrase["status"].as_str() {
                    Some("ready") => summary.ready += 1,
                    Some("failed") => summary.failed += 1,
                    _ => summary.pending += 1,
                }
            }
            serde_json::json!({"traces":traces,"track_id":track_id,"clip_id":clip_id,"voice":voice,"clip":clip,"phrases":statuses,"render_summary":summary,"version":version})
        };
        Ok(Response::new(humhum_api::pb::VocalReply { result_json:value.to_string(), audio }))
    }

    async fn audition_range(&self, request: Request<MediaRequest>) -> Result<Response<humhum_api::pb::AudioPreviewReply>, Status> {
        self.require_project()?;
        let (metadata, extensions, req) = request.into_parts();
        let args: humhum_schema::takes::RangeAudition = serde_json::from_str(&req.request_json)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let scratch = self.require_project()?.preview().map_err(|e| Status::internal(e.to_string()))?;
        let path = scratch.path().join("preview.wav");
        let render = RenderRequest { host_scratch: true, has_range: true, start_beat: args.range.start_beat, end_beat: args.range.end_beat,
            output_wav_path: path.to_string_lossy().into_owned(),
            audition_source_json: serde_json::to_string(&args.source).map_err(|e| Status::invalid_argument(e.to_string()))?,
            ..Default::default() };
        let reply = self.render_and_analyze(Request::from_parts(metadata, extensions, render)).await?.into_inner();
        let wav = if args.include_audio {
            tokio::task::spawn_blocking(move || crate::recording::audition::preview_wav(&path)).await
                .map_err(|e| Status::internal(e.to_string()))?.map_err(Status::internal)?
        } else { vec![] };
        let result_json = serde_json::json!({"range":args.range,"source":args.source,"commit_hash":reply.commit_hash,
            "project_version":reply.version.map(humhum_schema::ProjectVersion::from),
            "telemetry":serde_json::from_str::<serde_json::Value>(&reply.telemetry_json).map_err(|e| Status::internal(e.to_string()))?}).to_string();
        Ok(Response::new(humhum_api::pb::AudioPreviewReply { result_json, wav }))
    }

    async fn render_and_analyze(
        &self,
        request: Request<RenderRequest>,
    ) -> Result<Response<RenderReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let preview = request.metadata().get("humhum-range-preview").is_some_and(|v| v == "1");
        let req = request.into_inner();
        let windows: Vec<BeatRange> = if req.windows_json.is_empty() { vec![] } else {
            serde_json::from_str(&req.windows_json).map_err(|e| Status::invalid_argument(format!("invalid windows: {e}")))?
        };
        if windows.len()>128 || windows.iter().any(|w| !w.start_beat.is_finite() || !w.end_beat.is_finite()
            || w.start_beat<0.0 || w.end_beat<=w.start_beat || (req.has_range && (w.start_beat<req.start_beat || w.end_beat>req.end_beat))) {
            return Err(Status::invalid_argument("provide up to 128 positive measurement ranges inside the bounce"));
        }
        let preroll = req.preroll && req.has_range;
        let audition_source: Option<humhum_schema::takes::AuditionSource> = if req.audition_source_json.is_empty() { None }
            else { Some(serde_json::from_str(&req.audition_source_json).map_err(|e| Status::invalid_argument(e.to_string()))?) };
        let is_excerpt = req.excerpt.is_some() || audition_source.is_some();
        let history_target: Option<humhum_schema::history::HistoryTarget> = if req.history_target_json.is_empty() {
            None
        } else {
            if is_excerpt || !req.has_range || req.end_beat - req.start_beat > 128.0
                || req.output_wav_path.trim().is_empty() || !req.audition_id.is_empty()
                || !req.stems_directory.is_empty() || !req.stem_track_ids.is_empty()
            {
                return Err(Status::invalid_argument("history audition requires a stereo destination and a range of up to 128 beats"));
            }
            Some(serde_json::from_str(&req.history_target_json)
                .map_err(|error| Status::invalid_argument(format!("invalid historical render target: {error}")))?)
        };
        if is_excerpt && (!req.has_range || req.output_wav_path.trim().is_empty()
            || !req.stems_directory.is_empty() || !req.stem_track_ids.is_empty() || !req.audition_id.is_empty())
        {
            return Err(Status::invalid_argument("a proposal excerpt requires a beat range and a stereo WAV destination"));
        }
        let (state, version, profiles, commit_hash, excerpt_tempo_changed,paths) = {
            let core = self
                .shared
                .core
                .lock()
                .map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            let mut state = core.store.current_state();
            let mut commit_hash = String::new();
            let mut excerpt_tempo_changed = false;
            let mut rendered_version = core.project_version();
            if let Some(source) = &audition_source {
                if let humhum_schema::takes::AuditionSource::History { target } = source {
                    (commit_hash, state) = core.store.historical_state(target).map_err(|e| Status::not_found(e.to_string()))?;
                } else { commit_hash = core.store.head_commit().to_owned(); }
                crate::recording::audition::select(&mut state, source, BeatRange { start_beat: req.start_beat, end_beat: req.end_beat })?;
            }
            if let Some(target) = &history_target {
                (commit_hash, state) = core.store.historical_state(target)
                    .map_err(|error| Status::not_found(error.to_string()))?;
            }
            if let Some(excerpt) = &req.excerpt {
                let expected = excerpt.expected_version.as_ref()
                    .ok_or_else(|| Status::invalid_argument("a proposal excerpt requires its base project version"))?;
                if excerpt.use_candidate_base {
                    if audition_source.is_some() || expected.session_id != rendered_version.session_id
                        || expected.branch != rendered_version.branch || expected.head_commit.is_empty()
                    {
                        return Err(Status::failed_precondition("candidate belongs to a different project or branch"));
                    }
                    // Each alternative resolves the same immutable commit, even if HEAD moved
                    // while the preceding WAV was rendering. Never switch the live project.
                    state = core.store.candidate_source(&expected.head_commit)
                        .map_err(|error| Status::failed_precondition(error.to_string()))?;
                    commit_hash.clone_from(&expected.head_commit);
                    rendered_version.clone_from(expected);
                } else {
                    core.check_version(Some(expected))?;
                }
                if let Some(commands) = &excerpt.preview_command_json {
                    let command = serde_json::from_str(commands)
                        .map_err(|error| Status::invalid_argument(error.to_string()))?;
                    let (candidate, _) = humhum_state::ProjectStore::evaluate_command(&state, command)
                        .map_err(|error| Status::invalid_argument(error.to_string()))?;
                    if state.global.sample_rate != candidate.global.sample_rate {
                        return Err(Status::invalid_argument("proposal audio must use the same sample rate"));
                    }
                    excerpt_tempo_changed = state.global.tempo_map != candidate.global.tempo_map;
                    state = Arc::new(candidate);
                }
            }
            (
                state,
                rendered_version,
                core.profiles.clone(),
                commit_hash,
                excerpt_tempo_changed,core.paths()?,
            )
        };

        if req.has_range && (!req.start_beat.is_finite() || !req.end_beat.is_finite()
            || req.start_beat < 0.0 || req.end_beat <= req.start_beat)
        {
            return Err(Status::invalid_argument("render range must have finite beats and start < end"));
        }
        let range = if req.has_range {
            Some(BeatRange {
                start_beat: req.start_beat,
                end_beat: req.end_beat,
            })
        } else {
            None
        };
        let mut batch = None;
        if !req.host_scratch && (!req.stems_directory.is_empty() || is_excerpt
            || history_target.is_some() || !req.audition_id.is_empty()) {
            return Err(Status::invalid_argument("试听与临时文件仅由宿主分配"));
        }
        let wav_path = if req.output_wav_path.is_empty() {
            None
        } else if req.host_scratch {
            let file = PathBuf::from(&req.output_wav_path);
            humhum_paths::require_absolute(&file).map_err(|e| Status::invalid_argument(e.to_string()))?;
            if !req.stems_directory.is_empty() {
                humhum_paths::require_absolute(std::path::Path::new(&req.stems_directory))
                    .map_err(|e| Status::invalid_argument(e.to_string()))?;
            }
            Some(file)
        } else {
            humhum_paths::validate_name(&req.output_wav_path).map_err(|e| Status::invalid_argument(e.to_string()))?;
            if !req.output_wav_path.to_ascii_lowercase().ends_with(".wav") {
                return Err(Status::invalid_argument("渲染文件名应以 .wav 结尾"));
            }
            let export = workspace::ExportBatch::new(paths.clone(), req.output_wav_path)?;
            let file = PathBuf::from(export.destination());
            batch = Some(export);
            Some(file)
        };

        let (state, range) = if req.audition_id.is_empty() {
            (state, range)
        } else {
            if wav_path.is_none() || !req.stems_directory.is_empty() || !req.stem_track_ids.is_empty() {
                return Err(Status::invalid_argument("audition requires a stereo audio destination"));
            }
            let id = req.audition_id.parse().map_err(|_| Status::invalid_argument("invalid audition ID"))?;
            let (selected, bounds)=audition_selection(state, id).ok_or_else(|| Status::not_found("selected project audio is no longer available"))?;
            if let Some(r)=range && bounds.is_some_and(|b| r.start_beat < b.start_beat-1e-8 || r.end_beat > b.end_beat+1e-8) {
                return Err(Status::invalid_argument("requested audition range exceeds selection"));
            }
            (selected, range.or(bounds))
        };

        let stems = (!req.stems_directory.is_empty()).then(|| PathBuf::from(&req.stems_directory));
        let stem_tracks = req.stem_track_ids.iter().map(|id| id.parse::<humhum_schema::TrackId>())
            .collect::<Result<Vec<_>, _>>().map_err(|_| Status::invalid_argument("invalid stem track id"))?;
        if stems.is_some() != !stem_tracks.is_empty() || stem_tracks.len() > 4
            || (stems.is_some() && wav_path.is_none())
            || stem_tracks.iter().any(|id| !state.tracks.iter().any(|track| track.id == *id))
        {
            return Err(Status::invalid_argument("select up to four existing tracks and a master destination"));
        }
        let max_pcm_bytes = (!req.audition_id.is_empty()).then_some(req.audition_max_pcm_bytes);
        let revision = version.revision;
        let shared = Arc::clone(&self.shared);
        let queued = std::time::Instant::now();
        let (bounce, analysis) = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let _render_guard = shared
                .render_lock
                .lock()
                .map_err(|_| "render lock poisoned".to_string())?;
            let state=crate::project_media::prepared(&state,&paths).map_err(|e|e.to_string())?;
            let queue_ms = queued.elapsed().as_millis() as u64;
            let prepare = std::time::Instant::now();
            let deferred = match range {
                Some(r) if preview && !preroll && guard.is_some() && !is_excerpt && history_target.is_none()
                    && req.audition_id.is_empty() && stems.is_none() && r.end_beat - r.start_beat <= 128.0 =>
                    crate::vst3_manager::idle_preview_sources(&state, &profiles, r)?,
                _ => Default::default(),
            };
            let (mut bridge, mut vst3_ctx) = shared.vst3.prepare_offline_sources(&state, deferred)?;
            let mut plugins_ms = prepare.elapsed().as_millis() as u64;
            let compile = std::time::Instant::now();
            let mut reload_ms=0;
            let mut plan = compile_with_vst3(&state, revision, &profiles, Some(&vst3_ctx))
                .map_err(|e| format!("compile failed: {e}"))?;
            // The schedule check reserved one second for PDC. Rebuild with every
            // source if live plugin latencies exceed that margin.
            if !vst3_ctx.deferred.is_empty() && plan.pdc_report.total_latency_samples > plan.sample_rate as usize {
                let reload=std::time::Instant::now();
                drop(bridge);
                (bridge, vst3_ctx) = shared.vst3.prepare_offline_bounce(&state)?;
                reload_ms=reload.elapsed().as_millis() as u64;
                plugins_ms+=reload_ms;
                plan = compile_with_vst3(&state, revision, &profiles, Some(&vst3_ctx))
                    .map_err(|e| format!("compile failed: {e}"))?;
            }
            for node in &mut plan.nodes {
                if let humhum_compiler::CompiledNodeKind::Vst3Instrument { instance_id, muted, .. } = &mut node.kind
                    && vst3_ctx.deferred.contains(instance_id) {
                    *muted = true;
                }
            }
            if history_target.is_some() && let Some(range) = range {
                let frames = plan.tempo_map.beat_to_sample(range.end_beat)
                    .saturating_sub(plan.tempo_map.beat_to_sample(range.start_beat));
                if frames > u64::from(plan.sample_rate) * 120 || frames.saturating_mul(8) > 62 * 1024 * 1024 {
                    return Err("historical excerpt is too long; select a shorter beat range".into());
                }
            }
            if let Some(max_pcm_bytes) = max_pcm_bytes {
                let frames = range.map_or(plan.total_samples, |range| {
                    plan.tempo_map.beat_to_sample(range.end_beat)
                        .saturating_sub(plan.tempo_map.beat_to_sample(range.start_beat))
                }).saturating_add(plan.pdc_report.total_latency_samples as u64);
                if frames.saturating_mul(4).saturating_add(44) > max_pcm_bytes {
                    return Err("听辨渲染超过本地预算，请按小节或拍位选择更短区间。".into());
                }
            }
            let compile_ms = (compile.elapsed().as_millis() as u64).saturating_sub(reload_ms);
            let vocal = std::time::Instant::now();
            let roots = shared.diffsinger_roots();
            let is_excerpt = is_excerpt || history_target.is_some();
            let vocal_range = if is_excerpt || preroll {
                range.map(|range| BeatRange { start_beat: 0.0, end_beat: range.end_beat })
            } else { range };
            plan.audio_clips.extend(shared.vocal.offline_layers(&shared.app_root,&paths, &state, &roots, vocal_range)?);
            let vocals_ms = vocal.elapsed().as_millis() as u64;
            let plan = Arc::new(plan);
            let rendered = match (is_excerpt, range, wav_path.as_deref(), stems.as_deref()) {
                (true, Some(range), Some(path), None) => OfflineBounceEngine::render_excerpt(&plan, range, path, bridge),
                (_, _, Some(path), Some(stems)) => OfflineBounceEngine::render_stem_windows(&plan, range, path, stems, &stem_tracks, bridge, (&windows,preroll)),
                (_, _, path, _) => OfflineBounceEngine::render_master(&plan, range, path, bridge, preroll, &windows),
            };
            let mut result = rendered.map_err(|e| format!("offline render failed: {e}"))?;
            result.telemetry.skipped_plugins = shared.vst3.skipped_labels(&state)?;
            for track in &state.tracks {
                if let humhum_schema::SoundSource::ExternalVst3(cfg) = &track.source
                    && vst3_ctx.deferred.contains(&cfg.instance_id) {
                    result.telemetry.skipped_plugins.push(format!("{} · idle MIDI preset (range preview)", track.name));
                }
            }
            let (start, end) = range.map_or((0, plan.total_samples), |r| (
                plan.tempo_map.beat_to_sample(r.start_beat), plan.tempo_map.beat_to_sample(r.end_beat)
            ));
            let coverage = humhum_schema::telemetry::RenderCoverage::measured(
                start, end, plan.total_samples, plan.pdc_report.total_latency_samples as u64,
                result.total_frames as u64, preroll || is_excerpt,
            );
            let analysis=humhum_schema::telemetry::RenderAnalysis {
                coverage, queue_ms, plugins_ms, compile_ms, vocals_ms, engine_ms:result.render_ms,
                windows:std::mem::take(&mut result.windows),
            };
            Ok((result, analysis))
        })
        .await
        .map_err(|e| Status::internal(format!("render task panicked: {e}")))?
        .map_err(|error| Status::internal(format!("{error} (project version {version:?})")))?;

        let telemetry_json = serde_json::to_string(&bounce.telemetry)
            .map_err(|e| Status::internal(e.to_string()))?;
        let mut wav_path = bounce.wav_path.unwrap_or_default();
        if let Some(batch) = batch {
            wav_path = batch.receipt(&wav_path)?;
            batch.publish()?;
        }
        Ok(Response::new(RenderReply {
            analysis_json: serde_json::to_string(&analysis).map_err(|e|Status::internal(e.to_string()))?,
            telemetry_json,
            wav_path,
            render_ms: bounce.render_ms,
            version: Some(version),
            commit_hash,
            excerpt_tempo_changed,
        }))
    }

    async fn proposal_operation(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<humhum_api::pb::JsonReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let operation = serde_json::from_str(&request.into_inner().request_json)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let shared = Arc::clone(&self.shared);
        if let humhum_schema::agent::ProposalOperation::AdoptNotes {
            base,
            version,
            previous,
            mut selection,
            patches,
            lock,
        } = operation
        {
            if guard.is_some() {
                return Err(Status::permission_denied("仅用户可采纳候选。"));
            }
            if base.session_id != version.session_id || base.branch != version.branch {
                return Err(Status::failed_precondition(
                    "这组试听来自另一次打开的工程或其他分支，请在当前工程重新试听。",
                ));
            }
            let _edit = self.shared.project_edits.lock().await;
            let expected = ProjectVersion::from(version);
            let (dir, project) = {
                let core = shared
                    .core
                    .lock()
                    .map_err(|_| Status::internal("daemon state poisoned"))?;
                core.check_version(Some(&expected)).map_err(|_| {
                    Status::failed_precondition("确认后工程又有变化，请刷新后再采用。")
                })?;
                (core.paths()?.agent(), core.store.current_state())
            };
            let mut scope = humhum_state::precision::load(&dir, &expected.branch)
                .map_err(Status::failed_precondition)?;
            humhum_state::precision::locate_locks(&project, &mut scope);
            if previous != scope {
                return Err(Status::failed_precondition("保护已变化，请刷新。"));
            }
            if selection.note_ids.is_empty() || patches.is_empty() {
                return Err(Status::invalid_argument("没有可采用的音符改动。"));
            }
            humhum_state::precision::select(&project, &mut selection).map_err(|_| {
                Status::failed_precondition("试听中的片段或音符已移动或删除，请重新选择。")
            })?;
            let mut ids = std::collections::HashSet::new();
            if patches
                .iter()
                .any(|p| !selection.note_ids.contains(&p.note_id) || !ids.insert(p.note_id))
            {
                return Err(Status::invalid_argument("候选音符重复或超出采纳范围。"));
            }
            let cmd = Command::PatchNotes {
                track_id: selection.track_id,
                clip_id: selection.clip_id,
                patches,
            };
            let reply = self
                .edit_locked(
                    Some(&expected),
                    None,
                    (uuid::Uuid::new_v4().to_string(), false),
                    None,
                    false,
                    |mut candidate| {
                        let source = candidate.candidate_source(&base.head_commit).map_err(|_| {
                            Status::failed_precondition("找不到这组试听的来源版本，请重新生成试听。")
                        })?;
                        if base.head_commit != expected.head_commit {
                            humhum_state::precision::verify_candidate_notes(&source, &project, &selection)
                                .map_err(Status::failed_precondition)?;
                        }
                        let res = candidate
                            .apply_command(cmd)
                            .map_err(|e| Status::invalid_argument(e.to_string()))?;
                        let bounds = humhum_schema::precision::EditScope {
                            editable: Some(selection.clone()),
                            locked: vec![],
                        };
                        humhum_state::precision::verify(&bounds, &project, &res.state)
                            .map_err(Status::invalid_argument)?;
                        Ok((candidate, res))
                    },
                )
                .await?;
            let next = reply
                .project_version
                .ok_or_else(|| Status::internal("请核对采纳结果。"))?;
            let mut warnings = vec![];
            if lock {
                use humhum_schema::precision::NoteField::*;
                selection.fields = vec![Pitch, Timing, Velocity, Performance, Channel];
                scope.locked.push(selection);
                if let Err(e) = humhum_state::precision::save(&dir, &expected.branch, &scope) {
                    warnings.push(format!("采纳已执行，锁定失败：{e}"));
                }
            }
            let result = humhum_schema::agent::ProposalResult::Adopted {
                version: next.into(),
                warnings,
            };
            let result_json =
                serde_json::to_string(&result).map_err(|e| Status::internal(e.to_string()))?;
            return Ok(Response::new(humhum_api::pb::JsonReply { result_json }));
        }
        let _scope_lock = if matches!(
            &operation,
            humhum_schema::agent::ProposalOperation::EditScope {
                update: Some(_),
                ..
            }
        ) {
            if guard.is_some() {
                return Err(Status::permission_denied("仅用户可修改保护范围。"));
            }
            Some(self.shared.project_edits.lock().await)
        } else {
            None
        };
        let result = tokio::task::spawn_blocking(move || crate::proposals::operate(&shared, guard.as_ref(), operation))
            .await.map_err(|error| Status::internal(error.to_string()))??;
        let result_json = serde_json::to_string(&result).map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(humhum_api::pb::JsonReply { result_json }))
    }

    async fn export_midi(&self, request: Request<MediaRequest>) -> Result<Response<ExportReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let mut args:humhum_schema::media::ExportMidiArgs=serde_json::from_str(&request.request_json).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let (state, version, batch) = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(request.expected_version.as_ref())?;
            let batch=core.prepare_export(&args.path,"mid")?;
            args.path=batch.destination();
            (core.store.current_state(), core.project_version(),batch)
        };
        let result = tokio::task::spawn_blocking(move || {
            let mut result=crate::midi_export::export(&state, version.into(), args)?;
            result.path=batch.receipt(&result.path)?;
            batch.publish()?;
            Ok::<_,Status>(result)
        })
            .await.map_err(|e| Status::internal(e.to_string()))??;
        let result_json = serde_json::to_string(&result).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(ExportReply { result_json }))
    }

    async fn export_audio(
        &self,
        request: Request<MediaRequest>,
    ) -> Result<Response<ExportReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let request = request.into_inner();
        let mut args: humhum_schema::media::ExportAudioArgs = serde_json::from_str(&request.request_json)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        args.range = args.range.map(humhum_schema::numeric::range)
            .transpose().map_err(Status::invalid_argument)?;
        if let Some(x) = &mut args.target_lufs {
            *x = humhum_schema::numeric::Domain::Decibels
                .in_range(*x, -30., -5.).map_err(Status::invalid_argument)?;
        }
        if !matches!(args.sample_rate, 44_100 | 48_000 | 96_000)
        {
            return Err(Status::invalid_argument("invalid export sample rate"));
        }
        let (mut state, version, profiles,paths,batch) = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.check_version(request.expected_version.as_ref())?;
            let batch=core.prepare_export(&args.path,args.format.extension())?;
            args.path=batch.destination();
            ((*core.store.current_state()).clone(), core.project_version(), core.profiles.clone(),core.paths()?,batch)
        };
        state.global.sample_rate = args.sample_rate;
        let shared = Arc::clone(&self.shared);
        let revision = version.revision;
        let mut result = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let _guard = shared.render_lock.lock().map_err(|_| "render lock poisoned".to_string())?;
            crate::project_media::resolve_for_io(&mut state,&paths).map_err(|e|e.to_string())?;
            let (bridge, vst3_context) = shared.vst3.prepare_offline_bounce(&state)?;
            let mut plan = compile_with_vst3(&state, revision, &profiles, Some(&vst3_context)).map_err(|error| error.to_string())?;
            let roots = shared.diffsinger_roots();
            plan.audio_clips.extend(shared.vocal.offline_layers(&shared.app_root,&paths, &state, &roots, args.range)?);
            let mut result = humhum_audio::export::export(&plan, &args, bridge).map_err(|error| error.to_string())?;
            result.telemetry.skipped_plugins = shared.vst3.skipped_labels(&state)?;
            for path in std::iter::once(&mut result.path).chain(&mut result.stems) {
                *path=batch.receipt(path).map_err(|e|e.to_string())?;
            }
            batch.publish().map_err(|e|e.to_string())?;
            Ok(result)
        }).await.map_err(|error| Status::internal(error.to_string()))?
            .map_err(|error| Status::internal(format!("{error} (project version {version:?})")))?;
        result.version = Some(version.into());
        let result_json = serde_json::to_string(&result).map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(ExportReply { result_json }))
    }

    async fn subscribe_state(
        &self,
        request: Request<Empty>,
    ) -> Result<Response<Self::SubscribeStateStream>, Status> {
        let desktop = is_desktop_client(&request);
        let mut rx = self.shared.state_tx.subscribe();
        let mut shutdown_rx = self.shared.shutdown_tx.subscribe();
        let (tx, mpsc_rx) = mpsc::channel(64);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    item = rx.recv() => {
                        match item {
                            Ok(ev) => {
                                if tx.send(ev.into_event(desktop)).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(mpsc_rx))))
    }

    async fn subscribe_telemetry(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<Self::SubscribeTelemetryStream>, Status> {
        let mut rx = self.shared.telemetry_tx.subscribe();
        let mut shutdown_rx = self.shared.shutdown_tx.subscribe();
        let (tx, mpsc_rx) = mpsc::channel(32);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    item = rx.recv() => {
                        match item {
                            Ok(frame) => {
                                if tx.is_closed() {
                                    break;
                                }
                                // Non-blocking drop-if-slow so UI lag never stalls the 60Hz telemetry loop.
                                let _ = tx.try_send(Ok(frame));
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(mpsc_rx))))
    }

    async fn inspect_vst3_module(
        &self,
        request: Request<FilePathRequest>,
    ) -> Result<Response<Vst3PluginsReply>, Status> {
        let path = PathBuf::from(request.into_inner().file_path);
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vst3"))
        {
            return Err(Status::invalid_argument(
                "expected an absolute .vst3 module path",
            ));
        }
        let item = tokio::task::spawn_blocking(move || {
            crate::vst3_scan::scan_file(path, &std::sync::atomic::AtomicBool::new(false))
        })
        .await
        .map_err(|error| Status::internal(error.to_string()))?;
        if let Some(error) = item.error {
            return Err(Status::failed_precondition(error));
        }
        let plugins_json = serde_json::to_string(&item.plugins)
            .map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(Vst3PluginsReply {
            plugins_json,
            ..Default::default()
        }))
    }

    async fn scan_vst3_plugins(
        &self,
        request: Request<ScanVst3Request>,
    ) -> Result<Response<Vst3PluginsReply>, Status> {
        let job = self
            .shared
            .vst3_scans
            .start(&self.shared, request.into_inner())?;
        let progress = job.finish().await;
        if progress.status == Vst3ScanStatus::Cancelled {
            return Err(Status::cancelled("VST3 scan cancelled"));
        }
        let failures: Vec<_> = progress
            .items
            .into_iter()
            .filter(|item| item.error.is_some())
            .collect();
        if let Some(error) = progress.error {
            let first = failures.first().and_then(|item| {
                item.error
                    .as_ref()
                    .map(|err| format!("{}: {err}", item.path))
            });
            return Err(Status::internal(first.map_or_else(
                || error.clone(),
                |first| format!("{error}: {first}"),
            )));
        }
        let mut reply = self
            .list_vst3_plugins(Request::new(Empty {}))
            .await?
            .into_inner();
        reply.scan_failures_json = serde_json::to_string(&failures)
            .map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(reply))
    }

    async fn start_vst3_scan(
        &self,
        request: Request<ScanVst3Request>,
    ) -> Result<Response<Vst3ScanProgressReply>, Status> {
        let job = self
            .shared
            .vst3_scans
            .start(&self.shared, request.into_inner())?;
        scan_progress_reply(job.snapshot())
    }

    async fn get_active_vst3_scan(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<Vst3ScanProgressReply>, Status> {
        scan_progress_reply(self.shared.vst3_scans.active()?)
    }

    async fn get_vst3_scan(
        &self,
        request: Request<Vst3ScanJobRequest>,
    ) -> Result<Response<Vst3ScanProgressReply>, Status> {
        let job = self.shared.vst3_scans.get(&request.into_inner().id)?;
        scan_progress_reply(job.snapshot())
    }

    async fn cancel_vst3_scan(
        &self,
        request: Request<Vst3ScanJobRequest>,
    ) -> Result<Response<Vst3ScanProgressReply>, Status> {
        let request = request.into_inner();
        let job = self.shared.vst3_scans.get(&request.id)?;
        scan_progress_reply(match request.installation_id {
            Some(id) => job.cancel_sound(&id)?,
            None => job.cancel(),
        })
    }

    async fn list_vst3_plugins(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<Vst3PluginsReply>, Status> {
        let plugins = self.shared.vst3.list_plugins();
        let adapters = self
            .shared
            .vst3
            .adapters
            .read()
            .map_err(|_| Status::internal("VST3 adapter registry lock poisoned"))?;
        let plugins: Vec<_> = {
            let index = self
                .shared
                .instruments
                .read()
                .map_err(|_| Status::internal("instrument catalog lock poisoned"))?;
            plugins
                .into_iter()
                .map(|descriptor| index.describe(descriptor, &adapters))
                .collect()
        };
        let plugins_json =
            serde_json::to_string(&plugins).map_err(|e| Status::internal(e.to_string()))?;
        let adapter_diagnostics_json = serde_json::to_string(&adapters.diagnostics)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(Vst3PluginsReply {
            plugins_json,
            adapter_diagnostics_json,
            scan_failures_json: String::new(),
        }))
    }

    async fn list_adapter_capabilities(
        &self,
        request: Request<Vst3AdapterRequest>,
    ) -> Result<Response<Vst3AdapterReply>, Status> {
        let args = decode_adapter_request(request)?;
        let result = self.collect_adapter_capabilities(args).await?;
        encode_adapter_reply(&result)
    }

    async fn describe_adapter_capability(
        &self,
        request: Request<Vst3AdapterRequest>,
    ) -> Result<Response<Vst3AdapterReply>, Status> {
        let args = decode_adapter_request(request)?;
        let result = self.read_adapter_capability(args).await?;
        encode_adapter_reply(&result)
    }

    async fn call_adapter_capability(
        &self,
        request: Request<Vst3AdapterRequest>,
    ) -> Result<Response<Vst3AdapterReply>, Status> {
        let guard = project_guard(&request)?;
        let mut args: humhum_schema::vst3_adapter::CallVst3AdapterCapabilityArgs = decode_adapter_request(request)?;
        let paths = {
            let core = self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.paths()?
        };
        let batch = workspace::adapter_files(paths, &mut args.arguments)?;
        let mut result = self.execute_adapter_capability(args, guard).await?;
        if let Some(batch) = batch {
            let path = batch.destination();
            humhum_paths::reject_link(std::path::Path::new(&path)).map_err(|e|Status::internal(e.to_string()))?;
            if !std::path::Path::new(&path).is_file() {
                return Err(Status::internal("适配器未生成指定文件"));
            }
            result.export_path = Some(batch.receipt(&path)?);
            batch.publish()?;
        }
        encode_adapter_reply(&result)
    }

    async fn search_knowledge(
        &self,
        request: Request<humhum_api::pb::KnowledgeRequest>,
    ) -> Result<Response<humhum_api::pb::KnowledgeReply>, Status> {
        let args: humhum_schema::knowledge::SearchKnowledgeArgs =
            serde_json::from_str(&request.into_inner().request_json)
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let shared = self.shared.clone();
        let result = tokio::task::spawn_blocking(move || {
            let query = args.query.trim();
            if query.starts_with("i_")
                && query.len() == 22
                && query[2..].bytes().all(|b| b.is_ascii_hexdigit())
            {
                let catalog = shared
                    .instruments
                    .read()
                    .map_err(|_| Status::internal("instrument catalog lock poisoned"))?
                    .clone();
                let sound = catalog
                    .sound_for_knowledge(query)
                    .ok_or_else(|| Status::not_found("本机音色 ID 已失效，请重新搜索"))?;
                return shared
                    .knowledge
                    .lock()
                    .map_err(|_| Status::internal("knowledge lock poisoned"))?
                    .lookup_sound(sound)
                    .map_err(|e| Status::invalid_argument(e.to_string()));
            }
            shared
                .knowledge
                .lock()
                .map_err(|_| Status::internal("knowledge lock poisoned"))?
                .search(&args)
                .map_err(|e| Status::invalid_argument(e.to_string()))
        })
        .await
        .map_err(|e| Status::internal(e.to_string()))??;
        let reply_json =
            serde_json::to_string(&result).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(humhum_api::pb::KnowledgeReply { reply_json }))
    }

    async fn manage_knowledge(
        &self,
        request: Request<humhum_api::pb::KnowledgeRequest>,
    ) -> Result<Response<humhum_api::pb::KnowledgeReply>, Status> {
        let action = serde_json::from_str(&request.into_inner().request_json)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let shared = self.shared.clone();
        let result = tokio::task::spawn_blocking(move || {
            let snapshot = shared
                .instruments
                .read()
                .map_err(|_| Status::internal("instrument catalog lock poisoned"))?
                .clone();
            let sounds = snapshot.knowledge_sounds();
            shared
                .knowledge
                .lock()
                .map_err(|_| Status::internal("knowledge lock poisoned"))?
                .manage(action, &sounds)
                .map_err(|e| Status::invalid_argument(e.to_string()))
        })
        .await
        .map_err(|e| Status::internal(e.to_string()))??;
        let reply_json =
            serde_json::to_string(&result).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(humhum_api::pb::KnowledgeReply { reply_json }))
    }

    async fn search_instruments(
        &self,
        request: Request<Vst3AdapterRequest>,
    ) -> Result<Response<Vst3AdapterReply>, Status> {
        let args = decode_adapter_request(request)?;
        encode_adapter_reply(&self.search_adapter_instruments(args).await?)
    }

    async fn probe_instrument(
        &self,
        request: Request<Vst3AdapterRequest>,
    ) -> Result<Response<Vst3AdapterReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let args: humhum_schema::vst3_adapter::ProbeInstrumentArgs = decode_adapter_request(request)?;
        let shared = Arc::clone(&self.shared);
        let result = tokio::task::spawn_blocking(move || {
            let _offline = shared.render_lock.lock().map_err(|_| Status::internal("render lock poisoned"))?;
            let (config, version, rate) = {
                let core = shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
                core.check_guard(guard.as_ref())?;
                let state = core.store.current_state();
                let track = state.tracks.iter().find(|t| t.id == args.track_id)
                    .ok_or_else(|| Status::not_found("track not found"))?;
                (track.source.clone(), core.project_version(), state.global.sample_rate)
            };
            let response = shared.vst3.probe_keys(config, version.clone().into(), rate, &args)
                .map_err(Status::failed_precondition)?;
            let core = shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            if core.project_version() != version {
                return Err(Status::aborted("project changed during instrument probe"));
            }
            Ok(response)
        }).await.map_err(|e| Status::internal(e.to_string()))??;
        encode_adapter_reply(&result)
    }

    async fn load_instrument(
        &self,
        request: Request<Vst3AdapterRequest>,
    ) -> Result<Response<Vst3AdapterReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let args = decode_adapter_request(request)?;
        use humhum_schema::vst3_adapter::InstrumentRequest;
        match args {
            InstrumentRequest::Single(a) => {
                let mut rows = self.load_adapter_instruments(vec![a], guard).await?;
                encode_adapter_reply(&rows.pop().ok_or_else(|| Status::internal("missing instrument receipt"))?)
            }
            InstrumentRequest::Group(a) => encode_adapter_reply(&self.load_adapter_instruments(a.assignments, guard).await?),
        }
    }

    async fn open_vst3_editor(
        &self,
        request: Request<Vst3InstanceRequest>,
    ) -> Result<Response<StatusReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let instance_id = parse_instance_id(&request.into_inner().instance_id)?;
        let shared = Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || {
            let (process, slot, title) = {
                let core = shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
                core.check_guard(guard.as_ref())?;
                let state = core.store.current_state();
                let title = find_plugin_name(&state, instance_id).unwrap_or_else(|| "VST3 Editor".to_string());
                let (process, slot) = shared.vst3.lookup_rt_slot_in(&state, instance_id).map_err(Status::internal)?;
                (process, slot, title)
            };
            process.open_editor(slot as u32, title).map_err(|error| Status::internal(error.to_string()))?;
            let res = shared.vst3.ensure_current(instance_id, &process).map_err(Status::aborted);
            if shared.vst3.take_needs_plan_refresh() {
                HumhumGrpcService {
                    shared: Arc::clone(&shared),
                }
                .publish_hydrated_vst3_step();
            }
            res
        })
            .await
            .map_err(|e| Status::internal(format!("open_editor panicked: {e}")))??;
        Ok(Response::new(StatusReply {
            ok: true,
            message: format!("Opened VST3 editor for {instance_id}"),
        }))
    }

    async fn close_vst3_editor(
        &self,
        request: Request<Vst3InstanceRequest>,
    ) -> Result<Response<StatusReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let instance_id = parse_instance_id(&request.into_inner().instance_id)?;
        let shared = Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || {
            let found = {
                let core = shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
                core.check_guard(guard.as_ref())?;
                shared.vst3.lookup_loaded_rt_slot(instance_id)
            };
            let Some(found) = found else {
                return Ok::<_, Status>(());
            };
            let (process, slot) = found.map_err(Status::internal)?;
            process.close_editor(slot as u32).map_err(|error| Status::internal(error.to_string()))?;
            shared.vst3.ensure_current(instance_id, &process).map_err(Status::aborted)
        })
            .await
            .map_err(|e| Status::internal(format!("close_editor panicked: {e}")))??;
        Ok(Response::new(StatusReply {
            ok: true,
            message: format!("Closed VST3 editor for {instance_id}"),
        }))
    }

    async fn sync_vst3_state(
        &self,
        request: Request<Vst3InstanceRequest>,
    ) -> Result<Response<CommandReply>, Status> {
        self.require_project()?;
        let desktop = is_desktop_client(&request);
        let guard = project_guard(&request)?;
        let instance_id = parse_instance_id(&request.into_inner().instance_id)?;
        let version = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.project_version()
        };
        let shared = Arc::clone(&self.shared);
        let (state_blob, reported_latency_samples, captured) =
            tokio::task::spawn_blocking(move || shared.vst3.capture_state_blob(instance_id))
                .await
                .map_err(|e| Status::internal(format!("sync_vst3_state panicked: {e}")))?
                .map_err(Status::internal)?;

        let cmd = Command::UpdateVst3StateBlob {
            instance_id,
            state_blob,
            reported_latency_samples,
        };
        let reply = {
            let mut core = self
                .shared
                .core
                .lock()
                .map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_version(Some(&version))?;
            let mut candidate = core.store.clone();
            let res = candidate
                .apply_command(cmd)
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            let plan = self.prepare_plan(&mut core, &candidate, Some(captured))?;
            self.commit_routed_locked(&mut core, (candidate, res), guard.map_or_else(String::new, |guard| guard.call_id), false, desktop, plan)?
        };
        Ok(Response::new(reply))
    }

    async fn list_vst3_parameters(
        &self,
        request: Request<Vst3InstanceRequest>,
    ) -> Result<Response<Vst3ParamsReply>, Status> {
        self.require_project()?;
        let req = request.into_inner();
        let instance_id = parse_instance_id(&req.instance_id)?;
        let shared = Arc::clone(&self.shared);
        let params = tokio::task::spawn_blocking(move || {
            let listed = shared.vst3.list_parameters(instance_id, req.param_id);
            if shared.vst3.take_needs_plan_refresh() {
                HumhumGrpcService {
                    shared: Arc::clone(&shared),
                }
                .publish_hydrated_vst3_step();
            }
            listed
        })
            .await
            .map_err(|e| Status::internal(format!("list_vst3_parameters panicked: {e}")))?
            .map_err(Status::internal)?;
        let params_json =
            serde_json::to_string(&params).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(Vst3ParamsReply { params_json }))
    }

    async fn set_vst3_parameter(
        &self,
        request: Request<SetVst3ParamRequest>,
    ) -> Result<Response<SetVst3ParamReply>, Status> {
        self.require_project()?;
        let guard = project_guard(&request)?;
        let req = request.into_inner();
        let instance_id = parse_instance_id(&req.instance_id)?;
        if !req.normalized_value.is_finite() {
            return Err(Status::invalid_argument(
                "normalized_value must be finite".to_string(),
            ));
        }
        let _edit = self.shared.project_edits.lock().await;
        let version = {
            let core = self.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_guard(guard.as_ref())?;
            core.project_version()
        };
        let service = self.clone();
        let grouped = req.changes_json.is_some();
        let changes = if let Some(json) = req.changes_json {
            let changes: Vec<humhum_schema::vst3::Vst3ParameterChange> =
                serde_json::from_str(&json).map_err(|e| Status::invalid_argument(e.to_string()))?;
            let mut ids = std::collections::HashSet::new();
            if changes.is_empty() || changes.iter().any(|p| !ids.insert(p.param_id) || !(0.0..=1.0).contains(&p.normalized_value)) {
                return Err(Status::invalid_argument("Provide unique parameter IDs and values in 0..=1"));
            }
            changes.into_iter().map(|p| (0, Some(p.param_id), p.normalized_value)).collect()
        } else {
            vec![(
                req.param_index,
                req.param_id,
                humhum_schema::numeric::Domain::Native
                    .in_range(req.normalized_value, 0., 1.)
                    .map_err(Status::invalid_argument)?,
            )]
        };
        let (observed, committed_version) = tokio::task::spawn_blocking(move || {
            let (observed, state_blob, reported_latency_samples, staged) = service.shared.vst3
                .prepare_parameters(instance_id, &changes).map_err(Status::internal)?;
            let mut core = service.shared.core.lock().map_err(|_| Status::internal("daemon state poisoned"))?;
            core.check_version(Some(&version))?;
            let mut candidate = core.store.clone();
            let result = candidate.apply_command(Command::UpdateVst3StateBlob {
                instance_id, state_blob, reported_latency_samples,
            }).map_err(|error| Status::invalid_argument(error.to_string()))?;
            let plan = service.prepare_plan(&mut core, &candidate, Some(staged))?;
            let reply = service.commit_routed_locked(&mut core, (candidate, result),
                guard.map_or_else(String::new, |guard| guard.call_id), false, false, plan)?;
            Ok::<_, Status>((observed, reply.project_version))
        }).await.map_err(|error| Status::internal(error.to_string()))??;
        Ok(Response::new(SetVst3ParamReply {
            committed_version,
            ok: true,
            message: format!("Updated {} on {instance_id}", observed.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")),
            observed_parameter_json: if grouped { serde_json::to_string(&observed) } else { serde_json::to_string(&observed.first()) }
                .map_err(|error| Status::internal(error.to_string()))?,
        }))
    }

    async fn get_settings(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<SettingsReply>, Status> {
        let snap = {
            let cfg = self
                .shared
                .config
                .lock()
                .map_err(|_| Status::internal("daemon config poisoned"))?;
            cfg.snapshot()
        };
        let snapshot_json =
            serde_json::to_string(&snap).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(SettingsReply { snapshot_json }))
    }

    async fn update_settings(
        &self,
        request: Request<SettingsRequest>,
    ) -> Result<Response<SettingsReply>, Status> {
        let next: humhum_schema::AppSettings =
            serde_json::from_str(&request.into_inner().settings_json)
                .map_err(|e| Status::invalid_argument(format!("invalid settings_json: {e}")))?;
        let _edit=self.shared.project_edits.lock().await;
        let audio_changed={
            let config=self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?;
            config.validate_update(&next).map_err(|e| {
                if next.preferences.revision != config.settings().preferences.revision {
                    Status::aborted(e)
                } else {
                    Status::invalid_argument(e)
                }
            })?;
            config.settings().preferences.audio != next.preferences.audio
        };
        if audio_changed{
            let service=self.clone();
            let audio=next.preferences.audio.clone();
            tokio::task::spawn_blocking(move || service.configure_audio(&audio))
                .await.map_err(|error| Status::internal(error.to_string()))??;
        }
        let (snap, vocal_paths_changed, wake_all_dormant) = {
            let mut cfg = self
                .shared
                .config
                .lock()
                .map_err(|_| Status::internal("daemon config poisoned"))?;
            let old_paths = cfg.settings().paths.diffsinger_search_paths.clone();
            let old_include = cfg.settings().paths.include_default_diffsinger_paths;
            let old_lazy_dormant = cfg.settings().preferences.vst3_lazy_dormant_load;
            let snap = cfg.update_settings(next).map_err(Status::internal)?;
            let changed = old_paths != snap.settings.paths.diffsinger_search_paths
                || old_include != snap.settings.paths.include_default_diffsinger_paths;
            let wake_all = old_lazy_dormant && !snap.settings.preferences.vst3_lazy_dormant_load;
            (snap, changed, wake_all)
        };
        if vocal_paths_changed {
            self.shared.vocal.clear_failed();
            self.schedule_vocal(None);
        }
        if wake_all_dormant {
            let service = self.clone();
            tokio::task::spawn_blocking(move || service.wake_dormant_tracks(None));
        }
        let snapshot_json =
            serde_json::to_string(&snap).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(SettingsReply { snapshot_json }))
    }

    async fn switch_config_dir(
        &self,
        request: Request<ConfigDirRequest>,
    ) -> Result<Response<ConfigMigrationReply>, Status> {
        let new_dir = request.into_inner().new_dir;
        self.shared.persistence.flush().await.map_err(Status::internal)?;
        // Keep the SQLite file and local overrides at the same committed revision throughout the copy.
        let _knowledge = self.shared.knowledge.lock().map_err(|_| Status::internal("knowledge lock poisoned"))?;
        let report=self.shared.config.lock().map_err(|_|Status::internal("daemon config poisoned"))?
            .switch_config_dir(&new_dir).map_err(|e|Status::invalid_argument(e.to_string()))?;
        let report_json =
            serde_json::to_string(&report).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(ConfigMigrationReply { report_json }))
    }
}

fn parse_instance_id(raw: &str) -> Result<PluginInstanceId, Status> {
    raw.trim()
        .parse::<PluginInstanceId>()
        .map_err(|e| Status::invalid_argument(format!("invalid plugin instance_id '{raw}': {e}")))
}

pub fn convert_meter_frame(f: &humhum_schema::RealtimeMeterFrame) -> TelemetryFrame {
    let mut tracks = Vec::with_capacity(f.track_count);
    for t in &f.tracks[..f.track_count] {
        tracks.push(TrackMeter {
            track_id: t.track_id.to_string(),
            peak_l: t.peak_l,
            peak_r: t.peak_r,
            rms_l: t.rms_l,
            rms_r: t.rms_r,
            lufs_m: t.lufs_m,
            gain_reduction_db: t.gain_reduction_db,
        });
    }
    TelemetryFrame {
        playhead_beat: f.transport.playhead_beat,
        playhead_sec: f.transport.playhead_sec,
        is_playing: f.transport.is_playing,
        loop_enabled: f.transport.loop_enabled,
        metronome_enabled: f.transport.metronome_enabled,
        master_peak_l: f.master_peak_l,
        master_peak_r: f.master_peak_r,
        master_rms_l: f.master_rms_l,
        master_rms_r: f.master_rms_r,
        master_lufs_m: f.master_lufs_m,
        stereo_correlation: f.stereo_correlation,
        cpu_load: f.cpu_load,
        xrun_count: f.xrun_count,
        fft_bands_db: f.fft_bands_db[..SPECTRUM_BAND_COUNT].to_vec(),
        stereo_scope_lr: f.stereo_scope.into_iter().flatten().collect(),
        tracks,
    }
}
