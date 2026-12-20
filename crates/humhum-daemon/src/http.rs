use crate::service::{HumhumGrpcService, SharedDaemonState};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use humhum_api::client::{
    DESKTOP_CLIENT_METADATA, DecodedPatchReply, decode_branch_patch_reply, decode_patch_reply,
    decode_track_issues,
};
use humhum_api::pb::humhum_service_server::HumhumService;
use humhum_api::pb::{
    BranchRequest, CommandRequest, ConfigDirRequest, Empty, FilePathRequest, MediaRequest,
    RenderRequest, ScanVst3Request, SetVst3ParamRequest, SettingsRequest, TransportRequest,
    Vst3InstanceRequest, Vst3ScanJobRequest,
};
use humhum_schema::diagnostics::TrackIssue;
use humhum_schema::vst3::{Vst3ParameterWriteReceipt, Vst3ScanProgress};
use humhum_schema::{
    AppSettings, AppSettingsSnapshot, AudioTelemetry, BeatRange, BranchCommand, Command,
    ConfigMigrationReport, InstrumentProfile, LiveParamCommand, ProjectState, SPECTRUM_BAND_COUNT,
    StateDiffEvent, StatePatch, TransportCommand, Vst3ParamInfo, Vst3PluginDescriptor,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::convert::Infallible;
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc};
use tokio_stream::{StreamExt, wrappers::ReceiverStream};
use tonic::Request;

#[derive(Clone)]
struct HttpState {
    shared: Arc<SharedDaemonState>,
    grpc: HumhumGrpcService,
}

#[derive(Serialize)]
struct DaemonStatusJson {
    connected: bool,
    addr: String,
    version: String,
    pid: u32,
    audio_device: String,
    headless: bool,
    sample_rate: u32,
    buffer_frames: u32,
    spawned_by_desktop: bool,
    skipped_plugins: Vec<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct StateResponseJson {
    project_version: Option<humhum_api::pb::ProjectVersion>,
    revision: u64,
    active_branch: String,
    branches: Vec<String>,
    state: ProjectState,
    can_undo: bool,
    can_redo: bool,
    pdc_samples: u64,
    track_issues: Vec<TrackIssue>,
}

#[derive(Serialize)]
struct CommandReplyJson {
    project_version: Option<humhum_api::pb::ProjectVersion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    revision: u64,
    active_branch: String,
    branches: Vec<String>,
    diffs: Vec<StateDiffEvent>,
    state: ProjectState,
    can_undo: bool,
    can_redo: bool,
    pdc_samples: u64,
    track_issues: Vec<TrackIssue>,
}

#[derive(Serialize)]
struct TransportReplyJson {
    is_playing: bool,
    playhead_beat: f64,
    loop_enabled: bool,
    metronome_enabled: bool,
}

#[derive(Deserialize)]
struct RenderBody {
    range: Option<BeatRange>,
    output_wav_path: Option<String>,
}

#[derive(Serialize)]
struct RenderReplyJson {
    telemetry: AudioTelemetry,
    wav_path: Option<String>,
    render_ms: u64,
}

#[derive(Deserialize)]
struct FilePathBody {
    file_path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Vst3ScanBody {
    #[serde(default)]
    force: bool,
    #[serde(default)]
    refresh_installations: Vec<String>,
    #[serde(default)]
    search_paths: Vec<String>,
}

#[derive(Deserialize)]
struct Vst3InstanceBody {
    instance_id: String,
    param_id: Option<u32>,
}

#[derive(Deserialize)]
struct Vst3SetParamBody {
    instance_id: String,
    param_index: u32,
    normalized_value: f32,
}

#[derive(Deserialize)]
struct ConfigDirBody {
    new_dir: String,
}

#[derive(Serialize)]
struct StatusReplyJson {
    ok: bool,
    message: String,
}

#[derive(Serialize)]
struct TrackMeterJson {
    track_id: String,
    peak_l: f32,
    peak_r: f32,
    rms_l: f32,
    rms_r: f32,
    lufs_m: f32,
    gain_reduction_db: f32,
}

#[derive(Serialize)]
struct TelemetryJson {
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
    tracks: Vec<TrackMeterJson>,
}

#[derive(Serialize)]
struct StateEventJson {
    project_version: Option<humhum_api::pb::ProjectVersion>,
    revision: u64,
    active_branch: String,
    branches: Vec<String>,
    diffs: Value,
    state: Value,
    can_undo: bool,
    can_redo: bool,
    pdc_samples: u64,
    track_issues: Vec<TrackIssue>,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<StatePatch>,
}

#[derive(Deserialize, Default)]
struct UiProjectionQuery {
    #[serde(default)]
    ui_projection: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum HttpMutationReply {
    Patch(Box<DecodedPatchReply>),
    Full(Box<CommandReplyJson>),
}

fn ui_request<T>(inner: T, ui_projection: bool) -> Request<T> {
    let mut request = Request::new(inner);
    if ui_projection {
        request
            .metadata_mut()
            .insert(DESKTOP_CLIENT_METADATA, tonic::metadata::MetadataValue::from_static("1"));
    }
    request
}

fn map_api_err(e: humhum_api::ApiError) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn command_reply_to_http(
    r: humhum_api::pb::CommandReply,
    ui_projection: bool,
) -> Result<HttpMutationReply, (StatusCode, String)> {
    if ui_projection {
        return decode_patch_reply(r)
            .map(|patch| HttpMutationReply::Patch(Box::new(patch)))
            .map_err(map_api_err);
    }
    Ok(HttpMutationReply::Full(Box::new(CommandReplyJson {
        project_version: r.project_version,
        warnings: r.warnings,
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        diffs: serde_json::from_str(&r.diff_json).map_err(map_json_err)?,
        state: serde_json::from_str(&r.state_json).map_err(map_json_err)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        track_issues: decode_track_issues(&r.track_issues_json).map_err(map_json_err)?,
    })))
}

type HttpResult<T> = Result<Json<T>, (StatusCode, String)>;

fn map_tonic_err(e: tonic::Status) -> (StatusCode, String) {
    let code = match e.code() {
        tonic::Code::InvalidArgument => StatusCode::BAD_REQUEST,
        tonic::Code::AlreadyExists | tonic::Code::Aborted => StatusCode::CONFLICT,
        tonic::Code::NotFound => StatusCode::NOT_FOUND,
        tonic::Code::FailedPrecondition => StatusCode::PRECONDITION_FAILED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (code, e.message().to_string())
}

fn map_json_err(e: serde_json::Error) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn cors_middleware(req: axum::http::Request<axum::body::Body>, next: Next) -> Response {
    if req.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        add_cors_headers(resp.headers_mut());
        return resp;
    }
    let mut resp = next.run(req).await;
    add_cors_headers(resp.headers_mut());
    resp
}

fn add_cors_headers(headers: &mut axum::http::HeaderMap) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
}

pub fn router(shared: Arc<SharedDaemonState>) -> Router {
    let state = HttpState {
        grpc: HumhumGrpcService {
            shared: Arc::clone(&shared),
        },
        shared,
    };

    Router::new()
        .route("/api/status", get(get_status))
        .route("/api/state", get(get_state))
        .route("/api/media/waveforms", post(clip_waveforms))
        .route("/api/audio/routing", post(get_audio_routing))
        .route("/api/project/query", post(query_project))
        .route("/api/media/inspect", post(inspect_audio_media))
        .route("/api/media/recover", post(recover_audio_asset))
        .route("/api/audio/freeze", post(freeze_track))
        .route("/api/audio/automation-gesture",post(automation_gesture))
        .route("/api/audio/audition-range", post(audition_range))
        .route("/api/audio/live-param", post(post_live_param))
        .route("/api/profiles", get(get_profiles))
        .route("/api/command", post(post_command))
        .route("/api/workspace",get(get_workspace))
        .route("/api/project/close",post(close_project))
        .route("/api/project/settings",post(update_project_settings))
        .route("/api/project/new", post(post_new_project))
        .route("/api/media/import", post(post_import_media))
        .route("/api/project/dawproject", post(post_dawproject))
        .route("/api/vocal", post(post_vocal))
        .route("/api/media/export", post(post_export_audio))
        .route("/api/media/export-midi", post(post_export_midi))
        .route("/api/audio/devices", post(post_device_catalog))
        .route("/api/audio/recording", post(post_recording))
        .route("/api/undo", post(post_undo))
        .route("/api/redo", post(post_redo))
        .route("/api/branch", post(post_branch))
        .route("/api/project/history", post(post_history))
        .route("/api/project/history/audition", post(post_history_audition))
        .route("/api/transport", post(post_transport))
        .route("/api/render", post(post_render))
        .route("/api/save", post(post_save))
        .route("/api/load", post(post_load))
        .route("/api/load/progress", post(post_load_with_progress))
        .route("/api/vst3/scan", post(post_vst3_scan))
        .route("/api/vst3/scan/active", get(get_active_vst3_scan))
        .route("/api/vst3/scan/jobs", post(start_vst3_scan))
        .route("/api/vst3/scan/jobs/{id}", get(get_vst3_scan))
        .route("/api/vst3/scan/jobs/{id}/cancel", post(cancel_vst3_scan))
        .route("/api/vst3/list", get(get_vst3_list))
        .route("/api/vst3/sounds", post(search_vst3_sounds))
        .route("/api/vst3/open_editor", post(post_vst3_open_editor))
        .route("/api/vst3/close_editor", post(post_vst3_close_editor))
        .route("/api/vst3/sync_state", post(post_vst3_sync_state))
        .route("/api/vst3/params", post(post_vst3_params))
        .route("/api/vst3/set_param", post(post_vst3_set_param))
        .route("/api/settings", get(get_settings).post(post_settings))
        .route("/api/settings/config_dir", post(post_switch_config_dir))
        .route("/api/events/state", get(sse_state))
        .route("/api/events/telemetry", get(sse_telemetry))
        .layer(middleware::from_fn(cors_middleware))
        .with_state(state)
}

async fn get_status(State(st): State<HttpState>) -> HttpResult<DaemonStatusJson> {
    let info = st
        .grpc
        .get_daemon_info(Request::new(Empty {}))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(DaemonStatusJson {
        connected: true,
        addr: info.addr,
        version: info.version,
        pid: info.pid,
        audio_device: info.audio_device,
        headless: info.headless,
        sample_rate: info.sample_rate,
        buffer_frames: info.buffer_frames,
        spawned_by_desktop: false,
        skipped_plugins: info.skipped_plugins,
        error: None,
    }))
}

async fn get_state(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
) -> HttpResult<StateResponseJson> {
    let r = st
        .grpc
        .get_project_state(ui_request(Empty {}, query.ui_projection))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(StateResponseJson {
        project_version: r.project_version,
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        state: serde_json::from_str(&r.state_json).map_err(map_json_err)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        track_issues: decode_track_issues(&r.track_issues_json).map_err(map_json_err)?,
    }))
}

async fn clip_waveforms(
    State(st): State<HttpState>, Json(request): Json<humhum_api::pb::WaveformRequest>,
) -> HttpResult<humhum_api::pb::WaveformReply> {
    let reply = st.grpc.get_clip_waveforms(Request::new(request)).await.map_err(map_tonic_err)?;
    Ok(Json(reply.into_inner()))
}

async fn audition_range(State(st): State<HttpState>, Json(args): Json<humhum_schema::takes::RangeAudition>) -> HttpResult<serde_json::Value> {
    use base64::Engine;
    let request_json = serde_json::to_string(&args).map_err(map_json_err)?;
    let reply = st.grpc.audition_range(Request::new(humhum_api::pb::MediaRequest { request_json, ..Default::default() }))
        .await.map_err(map_tonic_err)?.into_inner();
    let mut result: serde_json::Value = serde_json::from_str(&reply.result_json).map_err(map_json_err)?;
    if !reply.wav.is_empty() { result["audio_base64"] = serde_json::json!(base64::engine::general_purpose::STANDARD.encode(reply.wav)); }
    Ok(Json(result))
}

async fn get_audio_routing(State(st): State<HttpState>, Json(page): Json<humhum_schema::query::QueryPage>) -> HttpResult<Value> {
    query_project(State(st), Json(humhum_schema::query::ProjectQuery::GetAudioRouting(page))).await
}

async fn query_project(State(st): State<HttpState>, Json(query): Json<humhum_schema::query::ProjectQuery>) -> HttpResult<Value> {
    let request_json = serde_json::to_string(&query).map_err(map_json_err)?;
    let reply = st.grpc.query_project(Request::new(humhum_api::pb::MediaRequest { request_json, ..Default::default() }))
        .await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&reply.result_json).map_err(map_json_err)?))
}

async fn inspect_audio_media(
    State(st): State<HttpState>,
    Json(query): Json<humhum_schema::media::InspectAudioMedia>,
) -> HttpResult<humhum_schema::media::AudioMediaReport> {
    let request_json = serde_json::to_string(&query).map_err(map_json_err)?;
    let reply = st
        .grpc
        .inspect_audio_media(Request::new(humhum_api::pb::MediaRequest {
            request_json,
            ..Default::default()
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&reply.result_json).map_err(map_json_err)?,
    ))
}

async fn automation_gesture(
    State(st): State<HttpState>,
    Json(query): Json<humhum_schema::automation::AutomationGesture>,
) -> HttpResult<Value> {
    let request_json = serde_json::to_string(&query).map_err(map_json_err)?;
    let result = st
        .grpc
        .automation_gesture(Request::new(humhum_api::pb::MediaRequest {
            request_json,
            ..Default::default()
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&result.result_json).map_err(map_json_err)?,
    ))
}

async fn freeze_track(
    State(st): State<HttpState>,
    Json(query): Json<humhum_schema::freeze::FreezeOperation>,
) -> HttpResult<Value> {
    let request_json = serde_json::to_string(&query).map_err(map_json_err)?;
    let result = st
        .grpc
        .freeze_track(Request::new(humhum_api::pb::MediaRequest {
            request_json,
            ..Default::default()
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&result.result_json).map_err(map_json_err)?,
    ))
}

async fn recover_audio_asset(
    State(st): State<HttpState>,
    Json(query): Json<humhum_schema::media::RecoverAudioAsset>,
) -> HttpResult<Value> {
    let request_json = serde_json::to_string(&query).map_err(map_json_err)?;
    let reply = st
        .grpc
        .recover_audio_asset(Request::new(humhum_api::pb::MediaRequest {
            request_json,
            ..Default::default()
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&reply.result_json).map_err(map_json_err)?,
    ))
}

async fn post_device_catalog(
    State(st): State<HttpState>,
    Json(backend): Json<humhum_schema::device::AudioBackend>,
) -> HttpResult<humhum_schema::device::DeviceCatalog> {
    let backend_json = serde_json::to_string(&backend).map_err(map_json_err)?;
    let r = st.grpc.list_audio_devices(Request::new(humhum_api::pb::DeviceRequest { backend_json }))
        .await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.catalog_json).map_err(map_json_err)?))
}

async fn post_recording(
    State(st): State<HttpState>,
    Json(action): Json<humhum_schema::device::RecordCommand>,
) -> HttpResult<humhum_schema::device::RecordingStatus> {
    let request_json = serde_json::to_string(&action).map_err(map_json_err)?;
    let r = st.grpc.control_recording(Request::new(humhum_api::pb::MediaRequest { request_json, ..Default::default() }))
        .await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.status_json).map_err(map_json_err)?))
}

async fn get_profiles(State(st): State<HttpState>) -> HttpResult<Vec<InstrumentProfile>> {
    let r = st
        .grpc
        .list_profiles(Request::new(Empty {}))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let profs: Vec<InstrumentProfile> =
        serde_json::from_str(&r.profiles_json).map_err(map_json_err)?;
    Ok(Json(profs))
}

async fn post_live_param(
    State(st): State<HttpState>,
    Json(cmd): Json<humhum_schema::numeric::EditInput<LiveParamCommand>>,
) -> HttpResult<StatusReplyJson> {
    let request_json = serde_json::to_string(&cmd).map_err(map_json_err)?;
    let r = st
        .grpc
        .set_live_param(Request::new(MediaRequest {
            request_json,
            ..Default::default()
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(StatusReplyJson {
        ok: r.ok,
        message: r.message,
    }))
}

async fn get_workspace(State(st):State<HttpState>)->HttpResult<humhum_schema::settings::WorkspaceSnapshot>{
    let r=st.grpc.get_workspace(Request::new(Empty{})).await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.result_json).map_err(map_json_err)?))
}
async fn close_project(State(st):State<HttpState>)->HttpResult<humhum_schema::settings::WorkspaceSnapshot>{
    let r=st.grpc.close_project(Request::new(Empty{})).await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.result_json).map_err(map_json_err)?))
}
async fn update_project_settings(State(st):State<HttpState>,Json(body):Json<humhum_schema::settings::ProjectSettingsUpdate>)->HttpResult<humhum_schema::settings::WorkspaceSnapshot>{
    let r=st.grpc.update_project_settings(Request::new(humhum_api::pb::MediaRequest{request_json:serde_json::to_string(&body).map_err(map_json_err)?,..Default::default()})).await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.result_json).map_err(map_json_err)?))
}

async fn post_new_project(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(body): Json<humhum_schema::media::NewProjectArgs>,
) -> HttpResult<StateResponseJson> {
    let r = st
        .grpc
        .create_project(ui_request(
            humhum_api::pb::ProjectNameRequest { name: body.name,directory:body.directory },
            query.ui_projection,
        ), body.model)
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(StateResponseJson {
        project_version: r.project_version,
        revision: r.revision, active_branch: r.active_branch, branches: r.branches,
        state: serde_json::from_str(&r.state_json).map_err(map_json_err)?,
        can_undo: r.can_undo, can_redo: r.can_redo, pdc_samples: r.pdc_samples,
        track_issues: decode_track_issues(&r.track_issues_json).map_err(map_json_err)?,
    }))
}

async fn post_vocal(
    State(st): State<HttpState>,
    Json(action): Json<humhum_schema::vocal::VocalAction>,
) -> HttpResult<Value> {
    let request_json = serde_json::to_string(&action).map_err(map_json_err)?;
    let reply = st.grpc.vocal_operation(Request::new(humhum_api::pb::MediaRequest {
        request_json, ..Default::default()
    })).await.map_err(map_tonic_err)?.into_inner();
    let mut result: Value = serde_json::from_str(&reply.result_json).map_err(map_json_err)?;
    if !reply.audio.is_empty() {
        use base64::Engine;
        result["audio_base64"] = serde_json::json!(base64::engine::general_purpose::STANDARD.encode(reply.audio));
    }
    Ok(Json(result))
}

async fn post_import_media(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(args): Json<humhum_schema::media::ImportMediaArgs>,
) -> HttpResult<HttpMutationReply> {
    let request_json = serde_json::to_string(&args).map_err(map_json_err)?;
    let r = st
        .grpc
        .import_media(ui_request(
            MediaRequest { request_json, ..Default::default() },
            query.ui_projection,
        ))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(command_reply_to_http(r, query.ui_projection)?))
}

async fn post_dawproject(
    State(st): State<HttpState>,
    Json(args): Json<humhum_schema::dawproject::DawProjectOperation>,
) -> HttpResult<humhum_schema::dawproject::DawProjectReceipt> {
    let request_json = serde_json::to_string(&args).map_err(map_json_err)?;
    let reply = st.grpc.daw_project_operation(Request::new(humhum_api::pb::MediaRequest { request_json, ..Default::default() }))
        .await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&reply.result_json).map_err(map_json_err)?))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum HttpCommand {
    Bound { command: Box<Command>, expected_version: humhum_api::pb::ProjectVersion },
    Plain(Box<Command>),
}

async fn post_command(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(humhum_schema::numeric::EditInput(input)): Json<
        humhum_schema::numeric::EditInput<HttpCommand>,
    >,
) -> HttpResult<HttpMutationReply> {
    let (cmd, expected_version) = match input {
        HttpCommand::Plain(cmd) => (cmd, None),
        HttpCommand::Bound { command, expected_version } => (command, Some(expected_version)),
    };
    let command_json = serde_json::to_string(&cmd).map_err(map_json_err)?;
    let request = ui_request(
        CommandRequest { command_json, expected_version, ..Default::default() },
        query.ui_projection,
    );
    let r = st
        .grpc
        .execute_command(request)
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(command_reply_to_http(r, query.ui_projection)?))
}

async fn post_export_midi(
    State(st): State<HttpState>,
    Json(args): Json<humhum_schema::media::ExportMidiArgs>,
) -> HttpResult<humhum_schema::media::ExportMidiResult> {
    let request_json = serde_json::to_string(&args).map_err(map_json_err)?;
    let r = st.grpc.export_midi(Request::new(humhum_api::pb::MediaRequest { request_json, ..Default::default() }))
        .await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.result_json).map_err(map_json_err)?))
}

async fn post_export_audio(
    State(st): State<HttpState>,
    Json(args): Json<humhum_schema::media::ExportAudioArgs>,
) -> HttpResult<humhum_schema::media::ExportAudioResult> {
    let request_json = serde_json::to_string(&args).map_err(map_json_err)?;
    let r = st.grpc.export_audio(Request::new(humhum_api::pb::MediaRequest { request_json, ..Default::default() }))
        .await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&r.result_json).map_err(map_json_err)?))
}

async fn post_undo(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
) -> HttpResult<HttpMutationReply> {
    let r = st
        .grpc
        .undo(ui_request(Empty {}, query.ui_projection))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(command_reply_to_http(r, query.ui_projection)?))
}

async fn post_redo(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
) -> HttpResult<HttpMutationReply> {
    let r = st
        .grpc
        .redo(ui_request(Empty {}, query.ui_projection))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(command_reply_to_http(r, query.ui_projection)?))
}

async fn post_branch(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(cmd): Json<BranchCommand>,
) -> HttpResult<HttpMutationReply> {
    let branch_command_json = serde_json::to_string(&cmd).map_err(map_json_err)?;
    let r = st
        .grpc
        .manage_branch(ui_request(BranchRequest { branch_command_json }, query.ui_projection))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    if query.ui_projection {
        return Ok(Json(HttpMutationReply::Patch(Box::new(
            decode_branch_patch_reply(r).map_err(map_api_err)?,
        ))));
    }
    Ok(Json(HttpMutationReply::Full(Box::new(CommandReplyJson {
        project_version: r.project_version,
        warnings: Vec::new(),
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        diffs: serde_json::from_str(&r.diff_json).map_err(map_json_err)?,
        state: serde_json::from_str(&r.state_json).map_err(map_json_err)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        track_issues: decode_track_issues(&r.track_issues_json).map_err(map_json_err)?,
    }))))
}

async fn post_history(
    State(st): State<HttpState>,
    Json(body): Json<HistoryBody>,
) -> HttpResult<Value> {
    let reply = st.grpc.project_history(Request::new(humhum_api::pb::MediaRequest {
        request_json: serde_json::to_string(&body.operation).map_err(map_json_err)?,
        expected_version: body.expected_version.map(Into::into),
        ..Default::default()
    })).await.map_err(map_tonic_err)?.into_inner();
    Ok(Json(serde_json::from_str(&reply.result_json).map_err(map_json_err)?))
}

#[derive(Deserialize)]
struct HistoryBody {
    operation: humhum_schema::history::HistoryOperation,
    expected_version: Option<humhum_schema::ProjectVersion>,
}

async fn post_history_audition(
    State(st): State<HttpState>,
    Json(args): Json<humhum_schema::history::AuditionProjectVersionArgs>,
) -> Result<Response, (StatusCode, String)> {
    let internal = |error: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    let directory = st.grpc.require_project().map_err(map_tonic_err)?.preview().map_err(internal)?;
    let file = directory.path().join("excerpt.wav");
    st.grpc.render_and_analyze(Request::new(RenderRequest {
        has_range: true,
        start_beat: args.range.start_beat,
        end_beat: args.range.end_beat,
        host_scratch: true,
        output_wav_path: file.to_string_lossy().into_owned(),
        history_target_json: serde_json::to_string(&args.target).map_err(map_json_err)?,
        ..Default::default()
    })).await.map_err(map_tonic_err)?;
    let bytes = tokio::fs::read(file).await.map_err(internal)?;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], bytes).into_response())
}

async fn post_transport(
    State(st): State<HttpState>,
    Json(cmd): Json<TransportCommand>,
) -> HttpResult<TransportReplyJson> {
    let transport_command_json = serde_json::to_string(&cmd).map_err(map_json_err)?;
    let r = st
        .grpc
        .control_transport(Request::new(TransportRequest {
            transport_command_json,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(TransportReplyJson {
        is_playing: r.is_playing,
        playhead_beat: r.playhead_beat,
        loop_enabled: r.loop_enabled,
        metronome_enabled: r.metronome_enabled,
    }))
}

async fn post_render(
    State(st): State<HttpState>,
    Json(body): Json<RenderBody>,
) -> HttpResult<RenderReplyJson> {
    let req = RenderRequest {
        has_range: body.range.is_some(),
        start_beat: body.range.map_or(0.0, |r| r.start_beat),
        end_beat: body.range.map_or(0.0, |r| r.end_beat),
        output_wav_path: body.output_wav_path.unwrap_or_default(),
        ..Default::default()
    };
    let r = st
        .grpc
        .render_and_analyze(Request::new(req))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let telemetry: AudioTelemetry = serde_json::from_str(&r.telemetry_json).map_err(map_json_err)?;
    Ok(Json(RenderReplyJson {
        telemetry,
        wav_path: if r.wav_path.is_empty() {
            None
        } else {
            Some(r.wav_path)
        },
        render_ms: r.render_ms,
    }))
}

async fn post_save(
    State(st): State<HttpState>,
    Json(body): Json<humhum_schema::SaveProjectArgs>,
) -> HttpResult<String> {
    let r = st
        .grpc
        .save_project(Request::new(humhum_api::pb::SaveProjectRequest {
            file_path: body.file_path.unwrap_or_default(),
            exclude_sessions:body.exclude_sessions,include_exports:body.include_exports,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(r.message))
}

async fn post_load(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(body): Json<FilePathBody>,
) -> HttpResult<StateResponseJson> {
    let r = st
        .grpc
        .load_project(ui_request(
            FilePathRequest { file_path: body.file_path },
            query.ui_projection,
        ))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(decode_load_state(r)?))
}

fn decode_load_state(r: humhum_api::pb::ProjectStateResponse) -> Result<StateResponseJson, (StatusCode, String)> {
    Ok(StateResponseJson {
        project_version: r.project_version,
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        state: serde_json::from_str(&r.state_json).map_err(map_json_err)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        track_issues: decode_track_issues(&r.track_issues_json).map_err(map_json_err)?,
    })
}

#[derive(Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum ProjectLoadMessage {
    Progress(humhum_schema::project_load::ProjectLoadProgress),
    Project(Box<StateResponseJson>),
    Error(String),
}

async fn post_load_with_progress(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(body): Json<FilePathBody>,
) -> Result<Response, (StatusCode, String)> {
    use humhum_api::pb::project_load_update::Update;
    let updates = st
        .grpc
        .load_project_with_progress(ui_request(
            FilePathRequest { file_path: body.file_path },
            query.ui_projection,
        ))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let lines = updates.map(|update| {
        let message = match update.map(|update| update.update) {
            Ok(Some(Update::ProgressJson(json))) => serde_json::from_str(&json)
                .map(ProjectLoadMessage::Progress).unwrap_or_else(|error| ProjectLoadMessage::Error(error.to_string())),
            Ok(Some(Update::Project(project))) => decode_load_state(project)
                .map(|project| ProjectLoadMessage::Project(Box::new(project)))
                .unwrap_or_else(|(_, error)| ProjectLoadMessage::Error(error)),
            Ok(None) => ProjectLoadMessage::Error("missing project load update".into()),
            Err(status) => ProjectLoadMessage::Error(status.message().into()),
        };
        let mut line = serde_json::to_vec(&message)?;
        line.push(b'\n');
        Ok::<_, serde_json::Error>(line)
    });
    Ok(([(header::CONTENT_TYPE, "application/x-ndjson")], Body::from_stream(lines)).into_response())
}

async fn post_vst3_scan(
    State(st): State<HttpState>,
    Json(body): Json<Vst3ScanBody>,
) -> HttpResult<Vec<Vst3PluginDescriptor>> {
    let r = st
        .grpc
        .scan_vst3_plugins(Request::new(ScanVst3Request {
            search_paths: body.search_paths,
            force: body.force,
            refresh_installations: body.refresh_installations,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let plugins = serde_json::from_str(&r.plugins_json).map_err(map_json_err)?;
    Ok(Json(plugins))
}

async fn start_vst3_scan(
    State(st): State<HttpState>,
    Json(body): Json<Vst3ScanBody>,
) -> HttpResult<Vst3ScanProgress> {
    let reply = st
        .grpc
        .start_vst3_scan(Request::new(ScanVst3Request {
            search_paths: body.search_paths,
            force: body.force,
            refresh_installations: body.refresh_installations,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&reply.progress_json).map_err(map_json_err)?,
    ))
}

async fn get_active_vst3_scan(State(st): State<HttpState>) -> HttpResult<Option<Vst3ScanProgress>> {
    let reply = st
        .grpc
        .get_active_vst3_scan(Request::new(Empty {}))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&reply.progress_json).map_err(map_json_err)?,
    ))
}

async fn get_vst3_scan(
    State(st): State<HttpState>,
    Path(id): Path<String>,
) -> HttpResult<Vst3ScanProgress> {
    let reply = st
        .grpc
        .get_vst3_scan(Request::new(Vst3ScanJobRequest {
            id,
            installation_id: None,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&reply.progress_json).map_err(map_json_err)?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelScanQuery {
    installation_id: Option<String>,
}

async fn cancel_vst3_scan(
    State(st): State<HttpState>,
    Path(id): Path<String>,
    Query(query): Query<CancelScanQuery>,
) -> HttpResult<Vst3ScanProgress> {
    let reply = st
        .grpc
        .cancel_vst3_scan(Request::new(Vst3ScanJobRequest {
            id,
            installation_id: query.installation_id,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(
        serde_json::from_str(&reply.progress_json).map_err(map_json_err)?,
    ))
}

async fn search_vst3_sounds(
    State(st): State<HttpState>,
    Json(query): Json<humhum_schema::vst3_adapter::SearchInstrumentsArgs>,
) -> HttpResult<humhum_schema::vst3_adapter::InstrumentSearchReply> {
    st.grpc
        .search_adapter_instruments(query)
        .await
        .map(Json)
        .map_err(map_tonic_err)
}

async fn get_vst3_list(
    State(st): State<HttpState>,
) -> HttpResult<Vec<humhum_schema::vst3::CatalogPlugin>> {
    let r = st
        .grpc
        .list_vst3_plugins(Request::new(Empty {}))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let plugins = serde_json::from_str(&r.plugins_json).map_err(map_json_err)?;
    Ok(Json(plugins))
}

async fn post_vst3_open_editor(
    State(st): State<HttpState>,
    Json(body): Json<Vst3InstanceBody>,
) -> HttpResult<StatusReplyJson> {
    let r = st
        .grpc
        .open_vst3_editor(Request::new(Vst3InstanceRequest {
            instance_id: body.instance_id,
            param_id: None,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(StatusReplyJson {
        ok: r.ok,
        message: r.message,
    }))
}

async fn post_vst3_close_editor(
    State(st): State<HttpState>,
    Json(body): Json<Vst3InstanceBody>,
) -> HttpResult<StatusReplyJson> {
    let r = st
        .grpc
        .close_vst3_editor(Request::new(Vst3InstanceRequest {
            instance_id: body.instance_id,
            param_id: None,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(StatusReplyJson {
        ok: r.ok,
        message: r.message,
    }))
}

async fn post_vst3_sync_state(
    State(st): State<HttpState>,
    Query(query): Query<UiProjectionQuery>,
    Json(body): Json<Vst3InstanceBody>,
) -> HttpResult<HttpMutationReply> {
    let r = st
        .grpc
        .sync_vst3_state(ui_request(
            Vst3InstanceRequest {
                instance_id: body.instance_id,
                param_id: None,
            },
            query.ui_projection,
        ))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(command_reply_to_http(r, query.ui_projection)?))
}

async fn post_vst3_params(
    State(st): State<HttpState>,
    Json(body): Json<Vst3InstanceBody>,
) -> HttpResult<Vec<Vst3ParamInfo>> {
    let r = st
        .grpc
        .list_vst3_parameters(Request::new(Vst3InstanceRequest {
            instance_id: body.instance_id,
            param_id: body.param_id,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let params: Vec<Vst3ParamInfo> =
        serde_json::from_str(&r.params_json).map_err(map_json_err)?;
    Ok(Json(params))
}

async fn post_vst3_set_param(
    State(st): State<HttpState>,
    Json(body): Json<Vst3SetParamBody>,
) -> HttpResult<Vst3ParameterWriteReceipt> {
    let r = st
        .grpc
        .set_vst3_parameter(Request::new(SetVst3ParamRequest {
            instance_id: body.instance_id,
            param_index: body.param_index,
            changes_json: None,
            param_id: None,
            normalized_value: body.normalized_value,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    Ok(Json(Vst3ParameterWriteReceipt {
        committed_version: r.committed_version.map(Into::into),
        ok: r.ok,
        message: r.message,
        observed_parameter: Some(serde_json::from_str(&r.observed_parameter_json).map_err(map_json_err)?),
    }))
}

async fn get_settings(State(st): State<HttpState>) -> HttpResult<AppSettingsSnapshot> {
    let r = st
        .grpc
        .get_settings(Request::new(Empty {}))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let snap: AppSettingsSnapshot =
        serde_json::from_str(&r.snapshot_json).map_err(map_json_err)?;
    Ok(Json(snap))
}

async fn post_settings(
    State(st): State<HttpState>,
    Json(body): Json<AppSettings>,
) -> HttpResult<AppSettingsSnapshot> {
    let settings_json = serde_json::to_string(&body).map_err(map_json_err)?;
    let r = st
        .grpc
        .update_settings(Request::new(SettingsRequest { settings_json }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let snap: AppSettingsSnapshot =
        serde_json::from_str(&r.snapshot_json).map_err(map_json_err)?;
    Ok(Json(snap))
}

async fn post_switch_config_dir(
    State(st): State<HttpState>,
    Json(body): Json<ConfigDirBody>,
) -> HttpResult<ConfigMigrationReport> {
    let r = st
        .grpc
        .switch_config_dir(Request::new(ConfigDirRequest {
            new_dir: body.new_dir,
        }))
        .await
        .map_err(map_tonic_err)?
        .into_inner();
    let report: ConfigMigrationReport =
        serde_json::from_str(&r.report_json).map_err(map_json_err)?;
    Ok(Json(report))
}

async fn sse_state(State(st): State<HttpState>, Query(query): Query<UiProjectionQuery>) -> impl IntoResponse {
    let mut rx = st.shared.state_tx.subscribe();
    let mut shutdown_rx = st.shared.shutdown_tx.subscribe();
    let (tx, mpsc_rx) = mpsc::channel::<Result<Event, Infallible>>(64);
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
                        Ok(notification) => {
                            let Ok(ev) = notification.into_event(query.ui_projection) else { break; };
                            let patch = (!ev.state_patch_json.is_empty())
                                .then(|| serde_json::from_str(&ev.state_patch_json).ok())
                                .flatten();
                            let payload = StateEventJson {
                                project_version: ev.project_version,
                                revision: ev.revision,
                                active_branch: ev.active_branch,
                                branches: ev.branches,
                                diffs: serde_json::from_str(&ev.diff_json).unwrap_or(Value::Array(vec![])),
                                state: serde_json::from_str(&ev.state_json).unwrap_or(Value::Null),
                                can_undo: ev.can_undo,
                                can_redo: ev.can_redo,
                                pdc_samples: ev.pdc_samples,
                                track_issues: decode_track_issues(&ev.track_issues_json).unwrap_or_default(),
                                summary: ev.summary,
                                patch,
                            };
                            if let Ok(json_str) = serde_json::to_string(&payload)
                                && tx.send(Ok(Event::default().data(json_str))).await.is_err()
                            {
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
    Sse::new(ReceiverStream::new(mpsc_rx)).keep_alive(KeepAlive::default())
}

async fn sse_telemetry(State(st): State<HttpState>) -> impl IntoResponse {
    let mut rx = st.shared.telemetry_tx.subscribe();
    let mut shutdown_rx = st.shared.shutdown_tx.subscribe();
    let (tx, mpsc_rx) = mpsc::channel::<Result<Event, Infallible>>(16);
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
                            let mut bands = frame.fft_bands_db;
                            if bands.len() < SPECTRUM_BAND_COUNT {
                                bands.resize(SPECTRUM_BAND_COUNT, -90.0);
                            }
                            let payload = TelemetryJson {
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
                                    .map(|t| TrackMeterJson {
                                        track_id: t.track_id,
                                        peak_l: t.peak_l,
                                        peak_r: t.peak_r,
                                        rms_l: t.rms_l,
                                        rms_r: t.rms_r,
                                        lufs_m: t.lufs_m,
                                        gain_reduction_db: t.gain_reduction_db,
                                    })
                                    .collect(),
                            };
                            if let Ok(json_str) = serde_json::to_string(&payload) {
                                let _ = tx.try_send(Ok(Event::default().data(json_str)));
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });
    Sse::new(ReceiverStream::new(mpsc_rx)).keep_alive(KeepAlive::default())
}
