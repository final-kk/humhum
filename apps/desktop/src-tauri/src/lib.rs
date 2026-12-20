mod agent;
mod creation;
mod performance;
mod daemon_launcher;
mod windows;
mod ui_settings;
mod storage;
mod instance;

use daemon_launcher::{DaemonStatus, DaemonSupervisor};
use humhum_api::{
    DecodedPatchReply, DecodedRenderReply, DecodedStateResponse, HumhumClient, decode_track_issues,
};
use humhum_schema::diagnostics::TrackIssue;
use humhum_schema::{
    BeatRange, BranchCommand, Command, InstrumentProfile, LiveParamCommand, SPECTRUM_BAND_COUNT,
    StatePatch, TransportCommand,
};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Mutex;

struct DesktopState {
    client: Mutex<Option<HumhumClient>>,
    status: Mutex<DaemonStatus>,
    daemon: DaemonSupervisor,
    startup_warning: std::sync::Mutex<Option<String>>,
}

#[tauri::command]
fn take_startup_warning(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<DesktopState>>,
) -> Result<Option<String>, String> {
    if window.label() != "main" {
        return Ok(None);
    }
    let mut warning = state.startup_warning.lock().map_err(|e| e.to_string())?;
    Ok(warning.take())
}

#[derive(Debug, Clone, Serialize)]
struct StateUpdatePayload {
    revision: u64,
    active_branch: String,
    branches: Vec<String>,
    diffs: serde_json::Value,
    state: serde_json::Value,
    can_undo: bool,
    can_redo: bool,
    pdc_samples: u64,
    track_issues: Vec<TrackIssue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<StatePatch>,
    summary: String,
    project_version: Option<humhum_api::pb::ProjectVersion>,
    call_id: String,
}

#[derive(Debug, Clone, Serialize)]
struct TrackMeterPayload {
    track_id: String,
    peak_l: f32,
    peak_r: f32,
    rms_l: f32,
    rms_r: f32,
    lufs_m: f32,
    gain_reduction_db: f32,
}

#[derive(Debug, Clone, Serialize)]
struct TelemetryPayload {
    playhead_beat: f64,
    playhead_sec: f64,
    is_playing: bool,
    loop_enabled: bool,
    metronome_enabled: bool,
    master_peak_l: f32,
    master_peak_r: f32,
    master_rms_l: f32,
    master_rms_r: f32,
    master_lufs_m: f32,
    stereo_correlation: f32,
    cpu_load: f32,
    xrun_count: u64,
    fft_bands_db: Vec<f32>,
    stereo_scope_lr: Vec<f32>,
    tracks: Vec<TrackMeterPayload>,
}

#[derive(Debug, Clone, Serialize)]
struct TransportReplyPayload {
    is_playing: bool,
    playhead_beat: f64,
    loop_enabled: bool,
    metronome_enabled: bool,
}

async fn ensure_client(desktop: &DesktopState) -> Result<HumhumClient, String> {
    if let Some(c) = desktop.client.lock().await.clone() {
        return Ok(c);
    }
    let (client, status) = desktop.daemon.connect().await?;
    *desktop.client.lock().await = Some(client.clone());
    *desktop.status.lock().await = status;
    Ok(client)
}

async fn drop_client_on_transport_err(desktop: &DesktopState, err: &humhum_api::ApiError) {
    if matches!(err, humhum_api::ApiError::Transport(_)) {
        *desktop.client.lock().await = None;
    }
}

#[tauri::command]
fn restart_daemon(state: State<'_, Arc<DesktopState>>) -> Result<(), String> {
    state.daemon.restart()
}

#[tauri::command]
async fn get_daemon_status(state: State<'_, Arc<DesktopState>>) -> Result<DaemonStatus, String> {
    let mut status = state.status.lock().await.clone();
    if !status.connected {
        match state.daemon.connect().await {
            Ok((client, fresh_status)) => {
                *state.client.lock().await = Some(client);
                *state.status.lock().await = fresh_status.clone();
                status = fresh_status;
            }
            Err(error) => return Ok(state.daemon.offline_status(error)),
        }
    }
    if let Ok(mut client) = ensure_client(&state).await
        && let Ok(info) = client.get_daemon_info().await
    {
        status.skipped_plugins = info.skipped_plugins;
        status.audio_device = info.audio_device;
        status.headless = info.headless;
        status.sample_rate = info.sample_rate;
        status.buffer_frames = info.buffer_frames;
    }
    Ok(status)
}

#[tauri::command]
async fn get_audio_routing(state: State<'_, Arc<DesktopState>>, page: humhum_schema::query::QueryPage) -> Result<serde_json::Value, String> {
    query_project(state, humhum_schema::query::ProjectQuery::GetAudioRouting(page)).await
}

#[tauri::command]
async fn query_project(state: State<'_, Arc<DesktopState>>, query: humhum_schema::query::ProjectQuery) -> Result<serde_json::Value, String> {
    ensure_client(&state).await?.query_project(&query).await.map_err(|err| err.to_string())
}

#[tauri::command]
async fn list_audio_devices(
    state: State<'_, Arc<DesktopState>>,
    backend: humhum_schema::device::AudioBackend,
) -> Result<humhum_schema::device::DeviceCatalog, String> {
    ensure_client(&state).await?.list_audio_devices(backend).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn control_recording(
    state: State<'_, Arc<DesktopState>>,
    action: humhum_schema::device::RecordCommand,
) -> Result<humhum_schema::device::RecordingStatus, String> {
    ensure_client(&state).await?.control_recording(&action).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn get_project_state(
    state: State<'_, Arc<DesktopState>>,
) -> Result<DecodedStateResponse, String> {
    let mut client = ensure_client(&state).await?;
    match client.get_desktop_project_state().await {
        Ok(resp) => Ok(resp),
        Err(e) => {
            drop_client_on_transport_err(&state, &e).await;
            Err(e.to_string())
        }
    }
}

#[tauri::command]
async fn get_workspace(state: State<'_, Arc<DesktopState>>)->Result<humhum_schema::settings::WorkspaceSnapshot,String>{
    ensure_client(&state).await?.get_workspace().await.map_err(|e|e.to_string())
}

#[tauri::command]
async fn close_project(state: State<'_, Arc<DesktopState>>)->Result<humhum_schema::settings::WorkspaceSnapshot,String>{
    ensure_client(&state).await?.close_project().await.map_err(|e|e.to_string())
}

#[tauri::command]
async fn update_project_settings(app:AppHandle,state:State<'_,Arc<DesktopState>>,update:humhum_schema::settings::ProjectSettingsUpdate)->Result<humhum_schema::settings::WorkspaceSnapshot,String>{
    let snapshot=ensure_client(&state).await?.update_project_settings(&update).await.map_err(|e|e.to_string())?;
    app.emit("humhum://workspace",&snapshot).map_err(|e|e.to_string())?;
    Ok(snapshot)
}

#[tauri::command]
async fn new_project(state: State<'_, Arc<DesktopState>>, name: String,directory:Option<String>) -> Result<DecodedStateResponse, String> {
    ensure_client(&state).await?.desktop_new_project(name,directory).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn automation_gesture(
    state: State<'_, Arc<DesktopState>>,
    query: humhum_schema::automation::AutomationGesture,
) -> Result<serde_json::Value, String> {
    ensure_client(&state)
        .await?
        .automation_gesture(&query)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn freeze_track(
    state: State<'_, Arc<DesktopState>>,
    query: humhum_schema::freeze::FreezeOperation,
) -> Result<serde_json::Value, String> {
    ensure_client(&state)
        .await?
        .freeze_track(&query)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn recover_audio_asset(state: State<'_, Arc<DesktopState>>, query: humhum_schema::media::RecoverAudioAsset) -> Result<(), String> {
    ensure_client(&state).await?.recover_audio_asset(&query).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn audition_range(state: State<'_, Arc<DesktopState>>, args: humhum_schema::takes::RangeAudition) -> Result<serde_json::Value, String> {
    let (mut result, wav) = ensure_client(&state).await?.audition_range(&args).await.map_err(|e| e.to_string())?;
    use base64::Engine;
    if !wav.is_empty() { result["audio_base64"] = serde_json::json!(base64::engine::general_purpose::STANDARD.encode(wav)); }
    Ok(result)
}

#[tauri::command]
async fn inspect_audio_media(state: State<'_, Arc<DesktopState>>, query: humhum_schema::media::InspectAudioMedia)
    -> Result<humhum_schema::media::AudioMediaReport, String> {
    ensure_client(&state).await?.inspect_audio_media(&query).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn get_clip_waveforms(
    state: State<'_, Arc<DesktopState>>, clip_ids: Vec<String>, bins: u32,
) -> Result<humhum_api::pb::WaveformReply, String> {
    ensure_client(&state).await?.get_clip_waveforms(clip_ids, bins).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn vocal_operation(
    state: State<'_, Arc<DesktopState>>, action: humhum_schema::vocal::VocalAction,
) -> Result<serde_json::Value, String> {
    let (mut result, audio) = ensure_client(&state).await?.vocal_operation(&action)
        .await.map_err(|error| error.to_string())?;
    if !audio.is_empty() {
        use base64::Engine;
        result["audio_base64"] = serde_json::json!(base64::engine::general_purpose::STANDARD.encode(audio));
    }
    Ok(result)
}

#[tauri::command]
async fn import_media(
    state: State<'_, Arc<DesktopState>>,
    args: humhum_schema::media::ImportMediaArgs,
) -> Result<DecodedPatchReply, String> {
    ensure_client(&state)
        .await?
        .desktop_import_media(&args)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn daw_project_operation(
    state: State<'_, Arc<DesktopState>>,
    action: humhum_schema::dawproject::DawProjectOperation,
    expected_version: Option<humhum_api::pb::ProjectVersion>,
) -> Result<humhum_schema::dawproject::DawProjectReceipt, String> {
    ensure_client(&state).await?.daw_project_operation(&action, expected_version).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn export_handoff(state:State<'_,Arc<DesktopState>>,version:humhum_schema::ProjectVersion,dry:bool)->Result<serde_json::Value,String>{
    let mut client=ensure_client(&state).await?.with_command_guard(version.into(),uuid::Uuid::new_v4().to_string());
    client.project_receipt(&humhum_schema::query::ProjectReceiptAction::Handoff{dry}).await.map_err(|e|e.to_string())
}
#[tauri::command]
async fn export_midi(
    state: State<'_, Arc<DesktopState>>,
    args: humhum_schema::media::ExportMidiArgs,
) -> Result<humhum_schema::media::ExportMidiResult, String> {
    ensure_client(&state).await?.export_midi(&args).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn export_audio(
    state: State<'_, Arc<DesktopState>>,
    args: humhum_schema::media::ExportAudioArgs,
) -> Result<humhum_schema::media::ExportAudioResult, String> {
    ensure_client(&state).await?.export_audio(&args).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn manage_knowledge(
    state: State<'_, Arc<DesktopState>>,
    action: humhum_schema::knowledge::KnowledgeAction,
) -> Result<humhum_schema::knowledge::KnowledgeResponse, String> {
    ensure_client(&state)
        .await?
        .manage_knowledge(&action)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn studio_instrument_tool(
    state: State<'_, Arc<DesktopState>>,
    name: String,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, String> {
    if name != "search_instruments" && !(name == "set_track_source" && arguments["source"]["type"] == "instrument") {
        return Err("Unsupported Sound Library action".into());
    }
    humhum_mcp::dispatch_tool(&mut ensure_client(&state).await?, &name, arguments).await
}

#[tauri::command]
async fn execute_command(
    state: State<'_, Arc<DesktopState>>,
    command: humhum_schema::numeric::EditInput<Command>,
    expected_version: Option<humhum_api::pb::ProjectVersion>,
) -> Result<DecodedPatchReply, String> {
    let mut client = ensure_client(&state).await?;
    match client
        .execute_desktop_command(&command.0, expected_version)
        .await
    {
        Ok(resp) => Ok(resp),
        Err(e) => {
            drop_client_on_transport_err(&state, &e).await;
            Err(e.to_string())
        }
    }
}

#[tauri::command]
async fn set_live_param(
    state: State<'_, Arc<DesktopState>>,
    cmd: humhum_schema::numeric::EditInput<LiveParamCommand>,
) -> Result<(), String> {
    let mut client = ensure_client(&state).await?;
    match client.set_live_param(&cmd.0).await {
        Ok(_) => Ok(()),
        Err(e) => {
            drop_client_on_transport_err(&state, &e).await;
            Err(e.to_string())
        }
    }
}

#[tauri::command]
async fn undo(state: State<'_, Arc<DesktopState>>) -> Result<DecodedPatchReply, String> {
    let mut client = ensure_client(&state).await?;
    client.desktop_undo().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn redo(state: State<'_, Arc<DesktopState>>) -> Result<DecodedPatchReply, String> {
    let mut client = ensure_client(&state).await?;
    client.desktop_redo().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn manage_branch(
    state: State<'_, Arc<DesktopState>>,
    command: BranchCommand,
    expected_version: Option<humhum_api::pb::ProjectVersion>,
) -> Result<DecodedPatchReply, String> {
    let mut client = ensure_client(&state).await?;
    if let Some(version) = expected_version {
        client = client.with_command_guard(version, uuid::Uuid::new_v4().to_string());
    }
    client
        .desktop_manage_branch(&command)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn project_history(
    state: State<'_, Arc<DesktopState>>,
    operation: humhum_schema::history::HistoryOperation,
    expected_version: Option<humhum_api::pb::ProjectVersion>,
) -> Result<serde_json::Value, String> {
    let mut client = ensure_client(&state).await?;
    client.project_history(&operation, expected_version).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn audition_project_version(
    state: State<'_, Arc<DesktopState>>,
    app: tauri::AppHandle,
    args: humhum_schema::history::AuditionProjectVersionArgs,
) -> Result<agent::media::AudioArtifact, String> {
    let mut client = ensure_client(&state).await?;
    agent::media::historical_preview(&agent::local::project_storage(&app,None).await?, &mut client, args).await.map(|(artifact, _)| artifact)
}

#[tauri::command]
async fn control_transport(
    state: State<'_, Arc<DesktopState>>,
    command: TransportCommand,
) -> Result<TransportReplyPayload, String> {
    let mut client = ensure_client(&state).await?;
    let r = client
        .control_transport(&command)
        .await
        .map_err(|e| e.to_string())?;
    Ok(TransportReplyPayload {
        is_playing: r.is_playing,
        playhead_beat: r.playhead_beat,
        loop_enabled: r.loop_enabled,
        metronome_enabled: r.metronome_enabled,
    })
}

#[tauri::command]
async fn render_and_analyze(
    state: State<'_, Arc<DesktopState>>,
    range: Option<BeatRange>,
    output_wav_path: Option<String>,
) -> Result<DecodedRenderReply, String> {
    let mut client = ensure_client(&state).await?;
    client
        .render_and_analyze(range, output_wav_path.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn flush_project_saves(
    state: State<'_, Arc<DesktopState>>,
) -> Result<humhum_schema::settings::ProjectSaveStatus, String> {
    ensure_client(&state).await?.flush_project_saves().await.map_err(|e|e.to_string())
}

#[tauri::command]
async fn save_project(
    app: AppHandle,
    state: State<'_, Arc<DesktopState>>,
    file_path: String,
    exclude_sessions:bool,
    include_exports:bool,
) -> Result<String, String> {
    let mut client = ensure_client(&state).await?;
    let r = client
        .save_project(humhum_schema::SaveProjectArgs{file_path:Some(file_path.clone()),exclude_sessions,include_exports})
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("humhum://project-saved", &file_path);
    Ok(r.message)
}

#[tauri::command]
async fn load_project(
    state: State<'_, Arc<DesktopState>>,
    file_path: String,
) -> Result<DecodedStateResponse, String> {
    let mut client = ensure_client(&state).await?;
    client.desktop_load_project(&file_path).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn load_project_with_progress(
    state: State<'_, Arc<DesktopState>>,
    file_path: String,
    progress: tauri::ipc::Channel<humhum_schema::project_load::ProjectLoadProgress>,
) -> Result<DecodedStateResponse, String> {
    let mut client = ensure_client(&state).await?;
    client
        .load_desktop_project_with_progress(&file_path, |update| { let _ = progress.send(update); })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_profiles(
    state: State<'_, Arc<DesktopState>>,
) -> Result<Vec<InstrumentProfile>, String> {
    let mut client = ensure_client(&state).await?;
    client.list_profiles().await.map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
struct Vst3StatusPayload {
    ok: bool,
    message: String,
}

#[tauri::command]
async fn start_vst3_scan(
    state: State<'_, Arc<DesktopState>>,
    search_paths: Option<Vec<String>>,
    force: Option<bool>,
    refresh_installations: Option<Vec<String>>,
) -> Result<humhum_schema::vst3::Vst3ScanProgress, String> {
    let mut client = ensure_client(&state).await?;
    client
        .start_vst3_scan(
            search_paths.unwrap_or_default(),
            force.unwrap_or_default(),
            refresh_installations.unwrap_or_default(),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_active_vst3_scan(
    state: State<'_, Arc<DesktopState>>,
) -> Result<Option<humhum_schema::vst3::Vst3ScanProgress>, String> {
    ensure_client(&state)
        .await?
        .get_active_vst3_scan()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_vst3_scan(
    state: State<'_, Arc<DesktopState>>,
    id: String,
) -> Result<humhum_schema::vst3::Vst3ScanProgress, String> {
    ensure_client(&state)
        .await?
        .get_vst3_scan(id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn cancel_vst3_scan(
    state: State<'_, Arc<DesktopState>>,
    id: String,
    installation_id: Option<String>,
) -> Result<humhum_schema::vst3::Vst3ScanProgress, String> {
    ensure_client(&state)
        .await?
        .cancel_vst3_scan(id, installation_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_vst3_plugins(
    state: State<'_, Arc<DesktopState>>,
) -> Result<Vec<humhum_schema::vst3::CatalogPlugin>, String> {
    let mut client = ensure_client(&state).await?;
    client.list_vst3_catalog().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_vst3_editor(
    state: State<'_, Arc<DesktopState>>,
    instance_id: String,
) -> Result<Vst3StatusPayload, String> {
    let id = instance_id
        .parse::<humhum_schema::PluginInstanceId>()
        .map_err(|e| format!("invalid instance_id: {e}"))?;
    let mut client = ensure_client(&state).await?;
    let r = client.open_vst3_editor(id).await.map_err(|e| e.to_string())?;
    Ok(Vst3StatusPayload {
        ok: r.ok,
        message: r.message,
    })
}

#[tauri::command]
async fn close_vst3_editor(
    state: State<'_, Arc<DesktopState>>,
    instance_id: String,
) -> Result<Vst3StatusPayload, String> {
    let id = instance_id
        .parse::<humhum_schema::PluginInstanceId>()
        .map_err(|e| format!("invalid instance_id: {e}"))?;
    let mut client = ensure_client(&state).await?;
    let r = client
        .close_vst3_editor(id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Vst3StatusPayload {
        ok: r.ok,
        message: r.message,
    })
}

#[tauri::command]
async fn sync_vst3_state(
    state: State<'_, Arc<DesktopState>>,
    instance_id: String,
) -> Result<DecodedPatchReply, String> {
    let id = instance_id
        .parse::<humhum_schema::PluginInstanceId>()
        .map_err(|e| format!("invalid instance_id: {e}"))?;
    let mut client = ensure_client(&state).await?;
    client.desktop_sync_vst3_state(id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_vst3_parameters(
    state: State<'_, Arc<DesktopState>>,
    instance_id: String,
    param_id: Option<u32>,
) -> Result<Vec<humhum_schema::Vst3ParamInfo>, String> {
    let id = instance_id
        .parse::<humhum_schema::PluginInstanceId>()
        .map_err(|e| format!("invalid instance_id: {e}"))?;
    let mut client = ensure_client(&state).await?;
    client
        .query_vst3_parameters(id, param_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_vst3_parameter(
    state: State<'_, Arc<DesktopState>>,
    instance_id: String,
    param_index: u32,
    normalized_value: f32,
) -> Result<humhum_schema::vst3::Vst3ParameterWriteReceipt, String> {
    let id = instance_id
        .parse::<humhum_schema::PluginInstanceId>()
        .map_err(|e| format!("invalid instance_id: {e}"))?;
    let mut client = ensure_client(&state).await?;
    client
        .set_vst3_parameter(id, param_index, normalized_value)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_shortcuts(
    window: tauri::WebviewWindow,
    profile: humhum_schema::shortcuts::ShortcutProfile,
) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;

    profile.validate()?;
    // The webview supplies a typed profile only. The native picker owns the destination.
    tokio::task::spawn_blocking(move || {
        let Some(file) = window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("JSON", &["json"])
            .set_file_name("humhum.shortcuts.json")
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|e| e.to_string())?;
        if !path.is_absolute()
            || !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            return Err("Invalid shortcut JSON destination".to_owned());
        }
        humhum_paths::write_json(&path, &profile).map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_settings(
    state: State<'_, Arc<DesktopState>>,
) -> Result<humhum_schema::AppSettingsSnapshot, String> {
    let mut client = ensure_client(&state).await?;
    client.get_settings().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_settings(
    app: AppHandle,
    state: State<'_, Arc<DesktopState>>,
    settings: humhum_schema::AppSettings,
) -> Result<humhum_schema::AppSettingsSnapshot, String> {
    let mut client = ensure_client(&state).await?;
    let snapshot = client
        .update_settings(&settings)
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("humhum://settings-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
async fn switch_config_dir(
    app: AppHandle,
    state: State<'_, Arc<DesktopState>>,
    new_dir: String,
) -> Result<humhum_schema::ConfigMigrationReport, String> {
    let mut client = ensure_client(&state).await?;
    let report = client
        .switch_config_dir(&new_dir)
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("humhum://settings-updated", &report.snapshot);
    Ok(report)
}

fn spawn_background_streams(app: AppHandle, desktop: Arc<DesktopState>) {
    tauri::async_runtime::spawn(async move {
        loop {
            match desktop.daemon.connect().await {
                Ok((client, status)) => {
                    *desktop.client.lock().await = Some(client.clone());
                    *desktop.status.lock().await = status.clone();
                    let _ = app.emit("humhum://daemon-status", status);

                    let mut state_client = client.clone();
                    let mut tel_client = client;
                    let app_state = app.clone();
                    let app_tel = app.clone();

                    let state_task = tauri::async_runtime::spawn(async move {
                        if let Ok(mut stream) = state_client.subscribe_desktop_state().await {
                            while let Ok(Some(ev)) = stream.message().await {
                                let diffs: serde_json::Value =
                                    serde_json::from_str(&ev.diff_json).unwrap_or(serde_json::json!([]));
                                let state_val: serde_json::Value =
                                    serde_json::from_str(&ev.state_json).unwrap_or(serde_json::Value::Null);
                                let patch = (!ev.state_patch_json.is_empty())
                                    .then(|| serde_json::from_str::<StatePatch>(&ev.state_patch_json).ok())
                                    .flatten();
                                let _ = app_state.emit(
                                    "humhum://state-update",
                                    StateUpdatePayload {
                                        revision: ev.revision,
                                        active_branch: ev.active_branch,
                                        branches: ev.branches,
                                        diffs,
                                        state: state_val,
                                        can_undo: ev.can_undo,
                                        can_redo: ev.can_redo,
                                        pdc_samples: ev.pdc_samples,
                                        track_issues: decode_track_issues(&ev.track_issues_json).unwrap_or_default(),
                                        patch,
                                        summary: ev.summary,
                                        project_version: ev.project_version,
                                        call_id: ev.call_id,
                                    },
                                );
                            }
                        }
                    });

                    let tel_task = tauri::async_runtime::spawn(async move {
                        if let Ok(mut stream) = tel_client.subscribe_telemetry().await {
                            let mut last_idle: Option<(f64, bool, bool, u64, f32, usize, std::time::Instant)> = None;
                            while let Ok(Some(frame)) = stream.message().await {
                                performance::observe(frame.cpu_load,frame.xrun_count);
                                let silent = frame.master_peak_l <= -89.5
                                    && frame.master_peak_r <= -89.5
                                    && frame.tracks.iter().all(|t| t.peak_l <= -89.5 && t.peak_r <= -89.5);
                                let now = std::time::Instant::now();
                                if !frame.is_playing && silent {
                                    if let Some((beat, lp, met, xruns, cpu, ntracks, emitted_at)) = last_idle
                                        && (frame.playhead_beat - beat).abs() < 1e-6
                                        && frame.loop_enabled == lp
                                        && frame.metronome_enabled == met
                                        && frame.xrun_count == xruns
                                        && (frame.cpu_load - cpu).abs() < 0.02
                                        && frame.tracks.len() == ntracks
                                        && now.duration_since(emitted_at) < std::time::Duration::from_millis(500)
                                    {
                                        continue;
                                    }
                                    last_idle = Some((
                                        frame.playhead_beat,
                                        frame.loop_enabled,
                                        frame.metronome_enabled,
                                        frame.xrun_count,
                                        frame.cpu_load,
                                        frame.tracks.len(),
                                        now,
                                    ));
                                } else {
                                    last_idle = None;
                                }

                                let mut bands = frame.fft_bands_db;
                                if bands.len() < SPECTRUM_BAND_COUNT {
                                    bands.resize(SPECTRUM_BAND_COUNT, -90.0);
                                }
                                let _ = app_tel.emit(
                                    "humhum://telemetry",
                                    TelemetryPayload {
                                        playhead_beat: frame.playhead_beat,
                                        playhead_sec: frame.playhead_sec,
                                        is_playing: frame.is_playing,
                                        loop_enabled: frame.loop_enabled,
                                        metronome_enabled: frame.metronome_enabled,
                                        master_peak_l: frame.master_peak_l,
                                        master_peak_r: frame.master_peak_r,
                                        master_rms_l: frame.master_rms_l,
                                        master_rms_r: frame.master_rms_r,
                                        master_lufs_m: frame.master_lufs_m,
                                        stereo_correlation: frame.stereo_correlation,
                                        cpu_load: frame.cpu_load,
                                        xrun_count: frame.xrun_count,
                                        fft_bands_db: bands,
                                        stereo_scope_lr: frame.stereo_scope_lr,
                                        tracks: frame
                                            .tracks
                                            .into_iter()
                                            .map(|t| TrackMeterPayload {
                                                track_id: t.track_id,
                                                peak_l: t.peak_l,
                                                peak_r: t.peak_r,
                                                rms_l: t.rms_l,
                                                rms_r: t.rms_r,
                                                lufs_m: t.lufs_m,
                                                gain_reduction_db: t.gain_reduction_db,
                                            })
                                            .collect(),
                                    },
                                );
                            }
                        }
                    });

                    let _ = tokio::join!(state_task, tel_task);

                    // Stream dropped: reset client and broadcast disconnected state before retry
                    *desktop.client.lock().await = None;
                    let mut disc = desktop.status.lock().await.clone();
                    disc.connected = false;
                    disc.error = Some("Daemon stream disconnected; reconnecting...".into());
                    *desktop.status.lock().await = disc.clone();
                    let _ = app.emit("humhum://daemon-status", disc);
                }
                Err(err) => {
                    let disc = desktop.daemon.offline_status(err);
                    let starting = disc.starting;
                    *desktop.status.lock().await = disc.clone();
                    let _ = app.emit("humhum://daemon-status", disc);
                    if starting {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if std::env::args_os().nth(1).is_some_and(|a|a=="--lab-worker"){
        agent::worker::main();
        return;
    }
    let launch=instance::Launch::parse(std::env::args_os().skip(1)).expect("启动参数无效");
    let paths=humhum_paths::AppPaths::resolve(launch.config.as_deref(),None).expect("无法定位应用配置目录");
    humhum_paths::ensure_writable(&paths.data).expect("应用配置目录不可写");
    let Some(instance)=instance::claim(&paths,launch.project.as_deref()).expect("桌面实例转交失败") else{return;};
    let pending=Arc::new(instance::Pending::new(launch.project));
    let ui_store=ui_settings::UiStore::new(paths.data.join("ui.json"));
    let cleanup_error=humhum_paths::cache::before_webview(&paths).err();
    let webview=paths.webview();
    humhum_paths::ensure_writable(&webview).expect("浏览器数据目录不可写");
    let shared_desktop = Arc::new(DesktopState {
        client: Mutex::new(None),
        status: Mutex::new(DaemonStatus::default()),
        daemon: DaemonSupervisor::new(paths,Arc::clone(&pending),launch.headless),
        startup_warning: std::sync::Mutex::new(cleanup_error.map(|error| error.to_string())),
    });
    let owner = Arc::clone(&shared_desktop);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::clone(&shared_desktop))
        .manage(agent::AgentController::default())
        .manage(agent::lab::Manager::default())
        .manage(pending)
        .manage(ui_store)
        .setup(move |app| {
            let config=app.config().app.windows.iter().find(|window|window.label=="main").ok_or("主窗口配置缺失")?;
            tauri::WebviewWindowBuilder::from_config(app,config)?.data_directory(webview).build()?;
            instance.serve(app.handle().clone())?;
            app.manage(instance);
            windows::attach_main_window_lifecycle(app);
            let handle = app.handle().clone();
            let desktop = Arc::clone(&shared_desktop);
            spawn_background_streams(handle, desktop);
            Ok(())
        })
        .manage(agent::local::Uploads::default())
        .invoke_handler(tauri::generate_handler![
            performance::studio_performance,
            take_startup_warning,
            ui_settings::get_ui_settings,ui_settings::update_ui_settings,
            storage::copy_export_batch,storage::storage_report,storage::schedule_cache_cleanup,storage::reveal_storage,storage::application_file,
            instance::next_open_request,
            get_daemon_status,
            restart_daemon,
            list_audio_devices,
            get_audio_routing,
            query_project,
            control_recording,
            get_project_state,
            get_clip_waveforms,
            inspect_audio_media,
            audition_range,
            creation::arrangement_candidates,
            creation::generate_drum_edit,
            creation::humming_source,
            creation::transcribe_humming,
            creation::cancel_humming,
            creation::render_creation_candidate,
            recover_audio_asset,
            freeze_track,
            automation_gesture,
            vocal_operation,
            get_workspace,close_project,update_project_settings,flush_project_saves,
            new_project,
            import_media,
            daw_project_operation,
            export_audio,
            export_handoff,
            export_midi,
            studio_instrument_tool,
            manage_knowledge,
            execute_command,
            set_live_param,
            undo,
            redo,
            manage_branch,
            project_history,
            audition_project_version,
            control_transport,
            render_and_analyze,
            save_project,
            load_project,
            load_project_with_progress,
            list_profiles,
            start_vst3_scan,
            get_active_vst3_scan,
            get_vst3_scan,
            cancel_vst3_scan,
            list_vst3_plugins,
            open_vst3_editor,
            close_vst3_editor,
            sync_vst3_state,
            list_vst3_parameters,
            set_vst3_parameter,
            get_settings,
            update_settings,
            export_shortcuts,
            switch_config_dir,
            agent::config::model_facts,
            agent::config::agent_settings,
            agent::config::agent_update_settings,
            agent::local::uploads::stage_agent_attachment,
            agent::local::read_agent_image,
            agent::memory::creative_memory,
            agent::lab::lab_action,
            agent::lab::lab_audio,
            agent::local::agent_usage,
            agent::local::read_agent_sessions,
            agent::local::save_agent_session,
            agent::local::delete_agent_session,
            agent::media::generate_music_ui,
            agent::media::music::music_assets,
            agent::media::music::stage_music_reference,
            agent::media::music::music_receipt,
            agent::media::cancel_music_ui,
            agent::media::read_agent_audio,
            agent::render_audio::read_agent_render_audio,
            agent::media::get_agent_audio,
            agent::media::insert_generated_audio,
            agent::config::agent_draft,
            agent::config::export_agent_config,
            agent::config::import_agent_config,
            agent::agent_start,
            agent::precision::agent_edit_scope,
            agent::precision::agent_create_candidates,
            agent::precision::agent_rebuild_candidates,
            agent::precision::agent_candidates,
            agent::precision::agent_candidate_audio,
            agent::precision::agent_adopt_candidate,
            agent::agent_decide,
            agent::agent_preview_proposal,
            agent::agent_save_proposal,
            agent::proposals::read_agent_proposal_audio,
            agent::proposals::rerender_committed_proposal_audio,
            agent::proposals::list_saved_proposals,
            agent::proposals::read_saved_proposal_audio,
            agent::proposals::refresh_saved_proposal,
            agent::proposals::apply_saved_proposal,
            agent::perception::agent_analyze_music,
            agent::agent_pause,
            agent::agent_cancel,
            agent::agent_set_mode,
            agent::questions::agent_engage_questions,
            agent::questions::agent_answer_questions,
            agent::drain_agent,
            agent::agent_audition_phrase,
            creation::control_jam,
            windows::open_dock_window,
            windows::focus_dock_window,
            windows::close_dock_window,
            windows::list_dock_windows,
            windows::open_preferences_window,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |_, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                owner.daemon.shutdown();
            }
        });
}
