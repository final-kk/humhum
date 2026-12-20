use crate::discovery::to_http_endpoint;
use crate::pb::humhum_service_client::HumhumServiceClient;
use crate::pb::{
    BranchReply, BranchRequest, CommandReply, CommandRequest, ConfigDirRequest, DaemonInfo, Empty,
    FilePathRequest, MediaRequest, ProjectNameRequest, ProjectStateResponse, ProjectVersion, RenderReply, RenderRequest, ScanVst3Request,
    SetVst3ParamRequest, SettingsRequest, StateUpdateEvent, StatusReply, TelemetryFrame,
    TransportReply, TransportRequest, Vst3AdapterRequest, Vst3InstanceRequest, Vst3ScanJobRequest,
};
use humhum_schema::diagnostics::TrackIssue;
use humhum_schema::vst3::{Vst3ParameterWriteReceipt, Vst3ScanItem, Vst3ScanProgress};
use humhum_schema::vst3_adapter::{
    CallVst3AdapterCapabilityArgs, DescribeVst3AdapterCapabilityArgs, InstrumentLoadReply,
    InstrumentSearchReply, ListVst3AdapterCapabilitiesArgs, LoadInstrumentArgs,
    SearchInstrumentsArgs, Vst3AdapterCallReply, Vst3AdapterCapabilityDescription,
    Vst3AdapterCapabilityList,
};
use humhum_schema::{
    AppSettings, AppSettingsSnapshot, AudioTelemetry, BeatRange, BranchCommand, Command,
    ConfigMigrationReport, InstrumentProfile, LiveParamCommand, PluginInstanceId, ProjectState,
    StateDiffEvent, StatePatch, TransportCommand, Vst3AdapterDiagnostic, Vst3ParamInfo,
    Vst3PluginDescriptor,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tonic::Streaming;
use tonic::transport::Channel;

pub const DESKTOP_CLIENT_METADATA: &str = "humhum-desktop-client";

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("gRPC transport error: {0}")]
    Transport(#[from] tonic::transport::Error),

    #[error("gRPC RPC status error: {0}")]
    Status(#[from] tonic::Status),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl ApiError {
    /// Returns `true` when the failure stems from a transport or unavailable connection
    /// rather than an RPC validation/precondition rejection or JSON error.
    #[must_use]
    pub fn is_connection_error(&self) -> bool {
        match self {
            Self::Transport(_) => true,
            Self::Status(st) => matches!(st.code(), tonic::Code::Unavailable),
            Self::Json(_) => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedStateResponse {
    #[serde(default)]
    pub track_issues: Vec<TrackIssue>,
    pub revision: u64,
    pub active_branch: String,
    pub branches: Vec<String>,
    pub state: ProjectState,
    pub can_undo: bool,
    pub can_redo: bool,
    pub pdc_samples: u64,
    pub project_version: Option<ProjectVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedCommandPreview {
    pub project_version: Option<ProjectVersion>,
    pub diffs: Vec<StateDiffEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedCommandReply {
    #[serde(default)]
    pub track_issues: Vec<TrackIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub revision: u64,
    pub active_branch: String,
    pub branches: Vec<String>,
    pub diffs: Vec<StateDiffEvent>,
    pub state: ProjectState,
    pub can_undo: bool,
    pub can_redo: bool,
    pub pdc_samples: u64,
    pub project_version: Option<ProjectVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedPatchReply {
    #[serde(default)]
    pub track_issues: Vec<TrackIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub revision: u64,
    pub active_branch: String,
    pub branches: Vec<String>,
    pub diffs: Vec<StateDiffEvent>,
    pub patch: StatePatch,
    pub can_undo: bool,
    pub can_redo: bool,
    pub pdc_samples: u64,
    pub project_version: Option<ProjectVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedRenderReply {
    pub analysis: humhum_schema::telemetry::RenderAnalysis,
    pub telemetry: AudioTelemetry,
    pub wav_path: Option<String>,
    pub render_ms: u64,
    pub version: Option<ProjectVersion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_hash: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub excerpt_tempo_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectGuard {
    pub version: ProjectVersion,
    pub exact: bool,
    pub call_id: String,
}

#[derive(Clone)]
pub struct HumhumClient {
    inner: HumhumServiceClient<Channel>,
    pub pronunciation_cache: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String,humhum_schema::vocal::VocalPronunciationCheck>>>,
    pub note_reads: crate::note_reads::NoteReads,
    command_guard: Option<ProjectGuard>,
    range_preview: bool,
    windows: Vec<BeatRange>,
    preroll: bool,
}

impl HumhumClient {
    pub async fn connect(addr: &str) -> Result<Self, ApiError> {
        let endpoint = to_http_endpoint(addr);
        let client = HumhumServiceClient::connect(endpoint).await?;
        Ok(Self {
            inner: client.max_decoding_message_size(64 * 1024 * 1024),
            note_reads: Default::default(),
            pronunciation_cache: Default::default(),
            command_guard: None,
            range_preview: false,
            windows: vec![],
            preroll: false,
        })
    }

    /// Applies the reviewed version to CQRS commands dispatched through this client clone.
    pub fn with_command_guard(mut self, version: ProjectVersion, call_id: String) -> Self {
        self.command_guard = Some(ProjectGuard { version, exact: true, call_id });
        self
    }

    pub fn with_project_binding(mut self, version: ProjectVersion, call_id: String) -> Self {
        self.command_guard = Some(ProjectGuard { version, exact: false, call_id });
        self
    }

    fn guarded<T>(&self, message: T) -> Result<tonic::Request<T>, ApiError> {
        let mut request = tonic::Request::new(message);
        if let Some(guard) = &self.command_guard {
            request.metadata_mut().insert_bin(
                "humhum-project-guard-bin",
                tonic::metadata::MetadataValue::from_bytes(&serde_json::to_vec(guard)?),
            );
        }
        Ok(request)
    }

    fn desktop_guarded<T>(&self, inner: T) -> Result<tonic::Request<T>, ApiError> {
        let mut request = self.guarded(inner)?;
        request
            .metadata_mut()
            .insert(DESKTOP_CLIENT_METADATA, tonic::metadata::MetadataValue::from_static("1"));
        Ok(request)
    }

    pub async fn set_live_param(&mut self, cmd: &LiveParamCommand) -> Result<StatusReply, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(cmd)?,
            ..Default::default()
        })?;
        Ok(self.inner.set_live_param(request).await?.into_inner())
    }

    pub async fn get_daemon_info(&mut self) -> Result<DaemonInfo, ApiError> {
        let resp = self.inner.get_daemon_info(Empty {}).await?;
        Ok(resp.into_inner())
    }

    pub async fn list_audio_devices(&mut self, backend: humhum_schema::device::AudioBackend)
        -> Result<humhum_schema::device::DeviceCatalog, ApiError> {
        let response = self.inner.list_audio_devices(crate::pb::DeviceRequest {
            backend_json: serde_json::to_string(&backend)?,
        }).await?.into_inner();
        Ok(serde_json::from_str(&response.catalog_json)?)
    }

    pub async fn control_recording(&mut self, action: &humhum_schema::device::RecordCommand)
        -> Result<humhum_schema::device::RecordingStatus, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(action)?,
            expected_version: self.command_guard.as_ref().filter(|guard| guard.exact).map(|guard| guard.version.clone()),
            call_id: self.command_guard.as_ref().map_or_else(String::new, |guard| guard.call_id.clone()),
        })?;
        let response = self.inner.control_recording(request).await?.into_inner();
        Ok(serde_json::from_str(&response.status_json)?)
    }

    pub async fn flush_project_saves(&mut self) -> Result<humhum_schema::settings::ProjectSaveStatus, ApiError> {
        let reply = self.inner.flush_project_saves(self.guarded(Empty {})?).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn get_workspace(&mut self)->Result<humhum_schema::settings::WorkspaceSnapshot,ApiError>{
        let reply=self.inner.get_workspace(Empty{}).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn update_project_settings(&mut self,update:&humhum_schema::settings::ProjectSettingsUpdate)->Result<humhum_schema::settings::WorkspaceSnapshot,ApiError>{
        let reply=self.inner.update_project_settings(MediaRequest{request_json:serde_json::to_string(update)?,..Default::default()}).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn close_project(&mut self)->Result<humhum_schema::settings::WorkspaceSnapshot,ApiError>{
        let request=self.guarded(Empty{})?;
        let reply=self.inner.close_project(request).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn get_project_state(&mut self) -> Result<DecodedStateResponse, ApiError> {
        let request = self.guarded(Empty {})?;
        let r = self.inner.get_project_state(request).await?.into_inner();
        decode_state_response(r)
    }

    pub async fn get_desktop_project_state(&mut self) -> Result<DecodedStateResponse, ApiError> {
        let request = self.desktop_guarded(Empty {})?;
        let r = self.inner.get_project_state(request).await?.into_inner();
        decode_state_response(r)
    }

    pub async fn get_agent_status(&mut self) -> Result<crate::pb::AgentStatus, ApiError> {
        Ok(self.inner.get_agent_status(Empty {}).await?.into_inner())
    }

    pub async fn query_project(&mut self, query: &humhum_schema::query::ProjectQuery) -> Result<serde_json::Value, ApiError> {
        let request = self.guarded(MediaRequest { request_json: serde_json::to_string(query)?, ..Default::default() })?;
        let response = self.inner.query_project(request).await?.into_inner();
        Ok(serde_json::from_str(&response.result_json)?)
    }

    pub async fn get_clip_waveforms(&mut self, clip_ids: Vec<String>, bins: u32) -> Result<crate::pb::WaveformReply, ApiError> {
        Ok(self.inner.get_clip_waveforms(crate::pb::WaveformRequest { clip_ids, bins }).await?.into_inner())
    }

    pub async fn new_project(&mut self, name: String, directory:Option<String>) -> Result<DecodedStateResponse, ApiError> {
        let request = self.guarded(ProjectNameRequest { name,directory })?;
        let response = self.inner.new_project(request).await?.into_inner();
        decode_state_response(response)
    }

    pub async fn desktop_new_project(&mut self, name: String, directory:Option<String>) -> Result<DecodedStateResponse, ApiError> {
        let request = self.desktop_guarded(ProjectNameRequest { name,directory })?;
        let response = self.inner.new_project(request).await?.into_inner();
        decode_state_response(response)
    }

    pub async fn import_media(&mut self, args: &humhum_schema::media::ImportMediaArgs) -> Result<DecodedCommandReply, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(args)?,
            expected_version: self.command_guard.as_ref().filter(|guard| guard.exact).map(|guard| guard.version.clone()),
            call_id: self.command_guard.as_ref().map_or_else(String::new, |guard| guard.call_id.clone()),
        })?;
        let response = self.inner.import_media(request).await?.into_inner();
        decode_command_reply(response)
    }

    pub async fn desktop_import_media(&mut self, args: &humhum_schema::media::ImportMediaArgs) -> Result<DecodedPatchReply, ApiError> {
        let request = self.desktop_guarded(MediaRequest {
            request_json: serde_json::to_string(args)?,
            expected_version: self.command_guard.as_ref().filter(|guard| guard.exact).map(|guard| guard.version.clone()),
            call_id: self.command_guard.as_ref().map_or_else(String::new, |guard| guard.call_id.clone()),
        })?;
        let response = self.inner.import_media(request).await?.into_inner();
        decode_patch_reply(response)
    }

    pub async fn export_midi(&mut self, args: &humhum_schema::media::ExportMidiArgs) -> Result<humhum_schema::media::ExportMidiResult, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(args)?,
            expected_version: self.command_guard.as_ref().filter(|guard| guard.exact).map(|guard| guard.version.clone()),
            call_id: self.command_guard.as_ref().map_or_else(String::new, |guard| guard.call_id.clone()),
        })?;
        let response = self.inner.export_midi(request).await?.into_inner();
        Ok(serde_json::from_str(&response.result_json)?)
    }

    pub async fn export_audio(&mut self, args: &humhum_schema::media::ExportAudioArgs) -> Result<humhum_schema::media::ExportAudioResult, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(args)?,
            expected_version: self.command_guard.as_ref().filter(|guard| guard.exact).map(|guard| guard.version.clone()),
            call_id: self.command_guard.as_ref().map_or_else(String::new, |guard| guard.call_id.clone()),
        })?;
        let response = self.inner.export_audio(request).await?.into_inner();
        Ok(serde_json::from_str(&response.result_json)?)
    }

    pub async fn execute_command(
        &mut self,
        cmd: &Command,
    ) -> Result<DecodedCommandReply, ApiError> {
        let guard = self.command_guard.as_ref();
        let expected = guard.filter(|guard| guard.exact).map(|guard| guard.version.clone());
        let call_id = guard.map(|guard| guard.call_id.clone()).unwrap_or_default();
        self.execute_command_at(cmd, expected, &call_id).await
    }

    pub async fn project_receipt(&mut self, action:&humhum_schema::query::ProjectReceiptAction)->Result<serde_json::Value,ApiError> {
        let request=self.guarded(MediaRequest {request_json:serde_json::to_string(action)?,
            expected_version:self.command_guard.as_ref().filter(|g|g.exact).map(|g|g.version.clone()),
            call_id:self.command_guard.as_ref().map(|g|g.call_id.clone()).unwrap_or_default()})?;
        let reply=self.inner.project_receipt(request).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn plan_edits(&mut self, steps:&[humhum_schema::edits::EditStep])
        ->Result<(humhum_schema::edits::PlannedGroup, ProjectVersion),ApiError> {
        let request=self.guarded(MediaRequest {request_json:serde_json::to_string(steps)?, ..Default::default()})?;
        let reply=self.inner.plan_edits(request).await?.into_inner();
        let version=reply.project_version.ok_or_else(||tonic::Status::internal("edit plan missing project version"))?;
        Ok((serde_json::from_str(&reply.plan_json)?,version))
    }

    pub async fn commit_edit_receipt(&mut self, cmd:&Command, version:ProjectVersion)->Result<DecodedCommandPreview,ApiError> {
        let request=self.guarded(CommandRequest {command_json:serde_json::to_string(cmd)?, expected_version:Some(version), approval_review:false,
            call_id:self.command_guard.as_ref().map(|guard|guard.call_id.clone()).unwrap_or_default()})?;
        let reply=self.inner.commit_edit_receipt(request).await?.into_inner();
        Ok(DecodedCommandPreview {project_version:reply.project_version,diffs:serde_json::from_str(&reply.diff_json)?})
    }

    pub async fn execute_planned(&mut self, cmd: &Command, version: ProjectVersion) -> Result<DecodedCommandReply, ApiError> {
        let id = self.command_guard.as_ref().map(|guard| guard.call_id.clone()).unwrap_or_default();
        self.execute_command_at(cmd, Some(version), &id).await
    }

    pub async fn execute_command_at(
        &mut self,
        cmd: &Command,
        expected_version: Option<ProjectVersion>,
        call_id: &str,
    ) -> Result<DecodedCommandReply, ApiError> {
        let req = CommandRequest {
            command_json: serde_json::to_string(cmd)?,
            expected_version,
            call_id: call_id.into(),
            approval_review: false,
        };
        let req = self.guarded(req)?;
        let r = self.inner.execute_command(req).await?.into_inner();
        decode_command_reply(r)
    }

    pub async fn execute_desktop_command(
        &mut self,
        cmd: &Command,
        expected_version: Option<ProjectVersion>,
    ) -> Result<DecodedPatchReply, ApiError> {
        let call_id = self
            .command_guard
            .as_ref()
            .map_or_else(String::new, |guard| guard.call_id.clone());
        let request = self.desktop_guarded(CommandRequest {
            command_json: serde_json::to_string(cmd)?,
            expected_version,
            call_id,
            approval_review: false,
        })?;
        decode_patch_reply(self.inner.execute_command(request).await?.into_inner())
    }

    pub async fn preview_command(
        &mut self,
        cmd: &Command,
        expected_version: ProjectVersion,
    ) -> Result<DecodedCommandPreview, ApiError> {
        self.preview_command_bound(cmd, Some(expected_version)).await
    }

    pub async fn preview_command_current(&mut self, cmd: &Command) -> Result<DecodedCommandPreview, ApiError> {
        self.preview_command_bound(cmd, None).await
    }

    async fn preview_command_bound(&mut self, cmd: &Command, expected_version: Option<ProjectVersion>)
        -> Result<DecodedCommandPreview, ApiError> {
        let preview = self.preview_request(cmd, expected_version, false).await?;
        Ok(DecodedCommandPreview {
            project_version: preview.project_version,
            diffs: serde_json::from_str(&preview.diff_json)?,
        })
    }

    pub async fn preview_approval(&mut self, cmd: &Command, version: ProjectVersion)
        -> Result<(Vec<StateDiffEvent>, humhum_schema::ApprovalReview), ApiError> {
        let preview = self.preview_request(cmd, Some(version.clone()), true).await?;
        if preview.project_version.as_ref() != Some(&version) {
            return Err(tonic::Status::failed_precondition("project version changed").into());
        }
        Ok((serde_json::from_str(&preview.diff_json)?, serde_json::from_str(&preview.review_json)?))
    }

    async fn preview_request(&mut self, cmd: &Command, expected_version: Option<ProjectVersion>, approval_review: bool)
        -> Result<crate::pb::CommandPreview, ApiError> {
        let req = self.guarded(CommandRequest {
            command_json: serde_json::to_string(cmd)?,
            expected_version,
            call_id: String::new(),
            approval_review,
        })?;
        Ok(self.inner.preview_command(req).await?.into_inner())
    }

    pub async fn undo(&mut self) -> Result<DecodedCommandReply, ApiError> {
        let request = self.guarded(Empty {})?;
        let r = self.inner.undo(request).await?.into_inner();
        decode_command_reply(r)
    }

    pub async fn desktop_undo(&mut self) -> Result<DecodedPatchReply, ApiError> {
        let request = self.desktop_guarded(Empty {})?;
        let r = self.inner.undo(request).await?.into_inner();
        decode_patch_reply(r)
    }

    pub async fn redo(&mut self) -> Result<DecodedCommandReply, ApiError> {
        let request = self.guarded(Empty {})?;
        let r = self.inner.redo(request).await?.into_inner();
        decode_command_reply(r)
    }

    pub async fn desktop_redo(&mut self) -> Result<DecodedPatchReply, ApiError> {
        let request = self.desktop_guarded(Empty {})?;
        let r = self.inner.redo(request).await?.into_inner();
        decode_patch_reply(r)
    }

    pub async fn manage_branch(
        &mut self,
        cmd: &BranchCommand,
    ) -> Result<DecodedCommandReply, ApiError> {
        let req = BranchRequest {
            branch_command_json: serde_json::to_string(cmd)?,
        };
        let req = self.guarded(req)?;
        let r = self.inner.manage_branch(req).await?.into_inner();
        decode_branch_reply(r)
    }

    pub async fn desktop_manage_branch(
        &mut self,
        cmd: &BranchCommand,
    ) -> Result<DecodedPatchReply, ApiError> {
        let req = BranchRequest {
            branch_command_json: serde_json::to_string(cmd)?,
        };
        let req = self.desktop_guarded(req)?;
        let r = self.inner.manage_branch(req).await?.into_inner();
        decode_branch_patch_reply(r)
    }

    pub async fn project_history(
        &mut self,
        operation: &humhum_schema::history::HistoryOperation,
        expected_version: Option<ProjectVersion>,
    ) -> Result<serde_json::Value, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(operation)?,
            expected_version,
            ..Default::default()
        })?;
        let reply = self.inner.project_history(request).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn automation_gesture(
        &mut self,
        args: &humhum_schema::automation::AutomationGesture,
    ) -> Result<serde_json::Value, ApiError> {
        let req = self.guarded(MediaRequest {
            request_json: serde_json::to_string(args)?,
            ..Default::default()
        })?;
        Ok(serde_json::from_str(
            &self
                .inner
                .automation_gesture(req)
                .await?
                .into_inner()
                .result_json,
        )?)
    }

    pub async fn freeze_track(
        &mut self,
        args: &humhum_schema::freeze::FreezeOperation,
    ) -> Result<serde_json::Value, ApiError> {
        let req = self.guarded(MediaRequest {
            request_json: serde_json::to_string(args)?,
            ..Default::default()
        })?;
        Ok(serde_json::from_str(
            &self.inner.freeze_track(req).await?.into_inner().result_json,
        )?)
    }

    pub async fn inspect_audio_media(&mut self, args: &humhum_schema::media::InspectAudioMedia)
        -> Result<humhum_schema::media::AudioMediaReport, ApiError> {
        let request = self.guarded(MediaRequest { request_json: serde_json::to_string(args)?, ..Default::default() })?;
        let reply = self.inner.inspect_audio_media(request).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn recover_audio_asset(&mut self, args: &humhum_schema::media::RecoverAudioAsset) -> Result<(), ApiError> {
        self.inner.recover_audio_asset(MediaRequest { request_json: serde_json::to_string(args)?, ..Default::default() }).await?;
        Ok(())
    }

    pub async fn save_project(&mut self, args: humhum_schema::SaveProjectArgs) -> Result<StatusReply, ApiError> {
        let request = self.guarded(crate::pb::SaveProjectRequest { file_path:args.file_path.unwrap_or_default(),exclude_sessions:args.exclude_sessions,include_exports:args.include_exports })?;
        let r = self
            .inner
            .save_project(request)
            .await?;
        Ok(r.into_inner())
    }

    pub async fn load_project(
        &mut self,
        file_path: &str,
    ) -> Result<DecodedStateResponse, ApiError> {
        let request = self.guarded(FilePathRequest { file_path: file_path.to_string() })?;
        let r = self.inner.load_project(request)
            .await?
            .into_inner();
        decode_state_response(r)
    }

    pub async fn desktop_load_project(
        &mut self,
        file_path: &str,
    ) -> Result<DecodedStateResponse, ApiError> {
        let request = self.desktop_guarded(FilePathRequest { file_path: file_path.to_string() })?;
        let r = self.inner.load_project(request)
            .await?
            .into_inner();
        decode_state_response(r)
    }

    pub async fn load_project_with_progress(
        &mut self,
        file_path: &str,
        mut progress: impl FnMut(humhum_schema::project_load::ProjectLoadProgress),
    ) -> Result<DecodedStateResponse, ApiError> {
        use crate::pb::project_load_update::Update;
        let request = self.guarded(FilePathRequest { file_path: file_path.to_string() })?;
        let mut stream = match self.inner.load_project_with_progress(request).await {
            Ok(response) => response.into_inner(),
            Err(status) if status.code() == tonic::Code::Unimplemented => return self.load_project(file_path).await,
            Err(status) => return Err(status.into()),
        };
        while let Some(message) = stream.message().await? {
            match message.update {
                Some(Update::ProgressJson(json)) => progress(serde_json::from_str(&json)?),
                Some(Update::Project(project)) => return decode_state_response(project),
                None => {}
            }
        }
        Err(tonic::Status::data_loss("project load stream ended before returning the project").into())
    }

    pub async fn load_desktop_project_with_progress(
        &mut self,
        file_path: &str,
        mut progress: impl FnMut(humhum_schema::project_load::ProjectLoadProgress),
    ) -> Result<DecodedStateResponse, ApiError> {
        use crate::pb::project_load_update::Update;
        let request = self.desktop_guarded(FilePathRequest { file_path: file_path.to_string() })?;
        let mut stream = match self.inner.load_project_with_progress(request).await {
            Ok(response) => response.into_inner(),
            Err(status) if status.code() == tonic::Code::Unimplemented => return self.desktop_load_project(file_path).await,
            Err(status) => return Err(status.into()),
        };
        while let Some(message) = stream.message().await? {
            match message.update {
                Some(Update::ProgressJson(json)) => progress(serde_json::from_str(&json)?),
                Some(Update::Project(project)) => return decode_state_response(project),
                None => {}
            }
        }
        Err(tonic::Status::data_loss("project load stream ended before returning the project").into())
    }

    pub async fn list_profiles(&mut self) -> Result<Vec<InstrumentProfile>, ApiError> {
        let r = self.inner.list_profiles(Empty {}).await?.into_inner();
        Ok(serde_json::from_str(&r.profiles_json)?)
    }

    pub async fn control_transport(
        &mut self,
        cmd: &TransportCommand,
    ) -> Result<TransportReply, ApiError> {
        let req = TransportRequest {
            transport_command_json: serde_json::to_string(cmd)?,
        };
        let req = self.guarded(req)?;
        Ok(self.inner.control_transport(req).await?.into_inner())
    }

    pub async fn control_jam(&mut self, command: &humhum_schema::creation::JamRequest) -> Result<humhum_schema::creation::JamReport, ApiError> {
        let request = self.guarded(TransportRequest { transport_command_json: serde_json::to_string(command)? })?;
        let result = self.inner.control_jam(request).await?.into_inner();
        Ok(serde_json::from_str(&result.result_json)?)
    }

    pub async fn control_phrase_audition(
        &mut self,
        command: &humhum_schema::agent::PhraseAudition,
    ) -> Result<u32, ApiError> {
        let request = self.guarded(TransportRequest { transport_command_json: serde_json::to_string(command)? })?;
        Ok(self.inner.control_phrase_audition(request).await?.into_inner().duration_ms)
    }

    pub async fn audition_range(&mut self, args: &humhum_schema::takes::RangeAudition) -> Result<(serde_json::Value, Vec<u8>), ApiError> {
        let request = self.guarded(crate::pb::MediaRequest { request_json: serde_json::to_string(args)?, ..Default::default() })?;
        let reply = self.inner.audition_range(request).await?.into_inner();
        Ok((serde_json::from_str(&reply.result_json)?, reply.wav))
    }

    pub async fn vocal_operation(
        &mut self, action: &humhum_schema::vocal::VocalAction,
    ) -> Result<(serde_json::Value, Vec<u8>), ApiError> {
        let request = self.guarded(crate::pb::MediaRequest {
            request_json: serde_json::to_string(action)?, ..Default::default()
        })?;
        let response = self.inner.vocal_operation(request).await?.into_inner();
        Ok((serde_json::from_str(&response.result_json)?, response.audio))
    }

    pub async fn render_and_analyze(
        &mut self,
        range: Option<BeatRange>,
        output_wav_path: Option<&str>,
    ) -> Result<DecodedRenderReply, ApiError> {
        self.render_request(RenderRequest {
            has_range: range.is_some(),
            start_beat: range.map_or(0.0, |r| r.start_beat),
            end_beat: range.map_or(0.0, |r| r.end_beat),
            output_wav_path: output_wav_path.unwrap_or_default().into(),
            windows_json: serde_json::to_string(&self.windows)?,
            preroll: self.preroll,
            ..Default::default()
        }).await
    }

    /// Native host only. The caller owns the temporary files or experiment evidence.
    pub async fn render_scratch(
        &mut self,
        range: Option<BeatRange>,
        output_wav_path: Option<&str>,
        stems_directory: Option<&str>,
        stem_track_ids: &[humhum_schema::TrackId],
    ) -> Result<DecodedRenderReply, ApiError> {
        self.render_selection(range, output_wav_path, stems_directory, stem_track_ids, None, 0).await
    }

    pub async fn render_audition(&mut self, id: &str, output_wav_path: &str, max_pcm_bytes: u64) -> Result<DecodedRenderReply, ApiError> {
        self.render_selection(None, Some(output_wav_path), None, &[], Some(id), max_pcm_bytes).await
    }

    pub async fn render_audition_range(&mut self, id: &str, range: Option<BeatRange>, output: &str, limit: u64) -> Result<DecodedRenderReply, ApiError> {
        self.render_selection(range, Some(output), None, &[], Some(id), limit).await
    }

    pub async fn render_clip_range(&mut self, id: humhum_schema::ClipId, range: BeatRange, output: &str, limit: u64) -> Result<DecodedRenderReply, ApiError> {
        self.render_selection(Some(range), Some(output), None, &[], Some(&id.to_string()), limit).await
    }

    async fn render_selection(
        &mut self,
        range: Option<BeatRange>,
        output_wav_path: Option<&str>,
        stems_directory: Option<&str>,
        stem_track_ids: &[humhum_schema::TrackId],
        audition_id: Option<&str>,
        audition_max_pcm_bytes: u64,
    ) -> Result<DecodedRenderReply, ApiError> {
        let req = RenderRequest {
            host_scratch: true,
            has_range: range.is_some(),
            start_beat: range.map_or(0.0, |r| r.start_beat),
            end_beat: range.map_or(0.0, |r| r.end_beat),
            output_wav_path: output_wav_path.unwrap_or("").to_string(),
            stems_directory: stems_directory.unwrap_or("").to_string(),
            stem_track_ids: stem_track_ids.iter().map(ToString::to_string).collect(),
            audition_id: audition_id.unwrap_or_default().to_owned(),
            audition_max_pcm_bytes,
            excerpt: None,
            history_target_json: String::new(),
            audition_source_json: String::new(),
            windows_json: serde_json::to_string(&self.windows)?,
            preroll: self.preroll,
        };
        self.render_request(req).await
    }

    pub async fn render_proposal_excerpt(
        &mut self,
        expected_version: ProjectVersion,
        candidate: Option<&Command>,
        range: BeatRange,
        output_wav_path: &str,
    ) -> Result<DecodedRenderReply, ApiError> {
        self.render_excerpt(expected_version, candidate, range, output_wav_path, false).await
    }

    pub async fn render_candidate_excerpt(
        &mut self,
        base: ProjectVersion,
        candidate: Option<&Command>,
        range: BeatRange,
        output_wav_path: &str,
    ) -> Result<DecodedRenderReply, ApiError> {
        self.render_excerpt(base, candidate, range, output_wav_path, true).await
    }

    async fn render_excerpt(
        &mut self,
        expected_version: ProjectVersion,
        candidate: Option<&Command>,
        range: BeatRange,
        output_wav_path: &str,
        use_candidate_base: bool,
    ) -> Result<DecodedRenderReply, ApiError> {
        self.render_request(RenderRequest {
            host_scratch: true,
            has_range: true,
            start_beat: range.start_beat,
            end_beat: range.end_beat,
            output_wav_path: output_wav_path.into(),
            excerpt: Some(crate::pb::RenderExcerpt {
                expected_version: Some(expected_version),
                preview_command_json: candidate.map(serde_json::to_string).transpose()?,
                use_candidate_base,
            }),
            ..Default::default()
        }).await
    }

    pub async fn render_history_excerpt(
        &mut self,
        target: &humhum_schema::history::HistoryTarget,
        range: BeatRange,
        output_wav_path: &str,
    ) -> Result<DecodedRenderReply, ApiError> {
        self.render_request(RenderRequest {
            host_scratch: true,
            has_range: true,
            start_beat: range.start_beat,
            end_beat: range.end_beat,
            output_wav_path: output_wav_path.into(),
            history_target_json: serde_json::to_string(target)?,
            ..Default::default()
        }).await
    }

    pub async fn proposal_operation(
        &mut self,
        operation: &humhum_schema::agent::ProposalOperation,
    ) -> Result<humhum_schema::agent::ProposalResult, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(operation)?,
            ..Default::default()
        })?;
        let reply = self.inner.proposal_operation(request).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub async fn daw_project_operation(
        &mut self,
        operation: &humhum_schema::dawproject::DawProjectOperation,
        expected_version: Option<ProjectVersion>,
    ) -> Result<humhum_schema::dawproject::DawProjectReceipt, ApiError> {
        let request = self.guarded(MediaRequest {
            request_json: serde_json::to_string(operation)?,
            expected_version,
            ..Default::default()
        })?;
        let reply = self.inner.daw_project_operation(request).await?.into_inner();
        Ok(serde_json::from_str(&reply.result_json)?)
    }

    pub fn with_range_preview(mut self) -> Self {
        self.range_preview = true;
        self
    }

    pub fn with_measurements(mut self, windows: Vec<BeatRange>, preroll: bool) -> Self {
        self.windows = windows;
        self.preroll = preroll;
        self
    }

    async fn render_request(&mut self, req: RenderRequest) -> Result<DecodedRenderReply, ApiError> {
        let mut req = self.guarded(req)?;
        if self.range_preview {
            req.metadata_mut().insert("humhum-range-preview", tonic::metadata::MetadataValue::from_static("1"));
        }
        let r: RenderReply = self.inner.render_and_analyze(req).await?.into_inner();
        let telemetry: AudioTelemetry = serde_json::from_str(&r.telemetry_json)?;
        Ok(DecodedRenderReply {
            analysis: serde_json::from_str(&r.analysis_json)?,
            telemetry,
            wav_path: if r.wav_path.is_empty() {
                None
            } else {
                Some(r.wav_path)
            },
            render_ms: r.render_ms,
            version: r.version,
            commit_hash: (!r.commit_hash.is_empty()).then_some(r.commit_hash),
            excerpt_tempo_changed: r.excerpt_tempo_changed,
        })
    }

    pub async fn subscribe_state(&mut self) -> Result<Streaming<StateUpdateEvent>, ApiError> {
        Ok(self.inner.subscribe_state(Empty {}).await?.into_inner())
    }

    pub async fn subscribe_desktop_state(&mut self) -> Result<Streaming<StateUpdateEvent>, ApiError> {
        let request = self.desktop_guarded(Empty {})?;
        Ok(self.inner.subscribe_state(request).await?.into_inner())
    }

    pub async fn subscribe_telemetry(&mut self) -> Result<Streaming<TelemetryFrame>, ApiError> {
        Ok(self.inner.subscribe_telemetry(Empty {}).await?.into_inner())
    }

    pub async fn inspect_vst3_module(
        &mut self,
        file_path: String,
    ) -> Result<Vec<Vst3PluginDescriptor>, ApiError> {
        let reply = self
            .inner
            .inspect_vst3_module(FilePathRequest { file_path })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.plugins_json)?)
    }

    pub async fn scan_vst3_plugins(
        &mut self,
        search_paths: Vec<String>,
    ) -> Result<Vec<Vst3PluginDescriptor>, ApiError> {
        self.scan_vst3_plugins_with_diagnostics(search_paths)
            .await
            .map(|(plugins, _, _)| plugins.into_iter().map(|p| p.descriptor).collect())
    }

    pub async fn scan_vst3_plugins_with_diagnostics(
        &mut self,
        search_paths: Vec<String>,
    ) -> Result<
        (
            Vec<humhum_schema::vst3::CatalogPlugin>,
            Vec<Vst3AdapterDiagnostic>,
            Vec<Vst3ScanItem>,
        ),
        ApiError,
    > {
        let r = self
            .inner
            .scan_vst3_plugins(ScanVst3Request {
                search_paths,
                ..Default::default()
            })
            .await?
            .into_inner();
        let diagnostics = if r.adapter_diagnostics_json.is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(&r.adapter_diagnostics_json)?
        };
        let failures = if r.scan_failures_json.is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(&r.scan_failures_json)?
        };
        Ok((
            serde_json::from_str(&r.plugins_json)?,
            diagnostics,
            failures,
        ))
    }

    pub async fn start_vst3_scan(
        &mut self,
        search_paths: Vec<String>,
        force: bool,
        refresh_installations: Vec<String>,
    ) -> Result<Vst3ScanProgress, ApiError> {
        let reply = self
            .inner
            .start_vst3_scan(ScanVst3Request {
                search_paths,
                force,
                refresh_installations,
            })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.progress_json)?)
    }

    pub async fn get_active_vst3_scan(&mut self) -> Result<Option<Vst3ScanProgress>, ApiError> {
        let reply = self
            .inner
            .get_active_vst3_scan(Empty {})
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.progress_json)?)
    }

    pub async fn get_vst3_scan(&mut self, id: String) -> Result<Vst3ScanProgress, ApiError> {
        let reply = self
            .inner
            .get_vst3_scan(Vst3ScanJobRequest {
                id,
                installation_id: None,
            })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.progress_json)?)
    }

    pub async fn cancel_vst3_scan(
        &mut self,
        id: String,
        installation_id: Option<String>,
    ) -> Result<Vst3ScanProgress, ApiError> {
        let reply = self
            .inner
            .cancel_vst3_scan(Vst3ScanJobRequest {
                id,
                installation_id,
            })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.progress_json)?)
    }

    pub async fn list_vst3_catalog(
        &mut self,
    ) -> Result<Vec<humhum_schema::vst3::CatalogPlugin>, ApiError> {
        let r = self.inner.list_vst3_plugins(Empty {}).await?.into_inner();
        Ok(serde_json::from_str(&r.plugins_json)?)
    }

    pub async fn list_vst3_plugins(&mut self) -> Result<Vec<Vst3PluginDescriptor>, ApiError> {
        let r = self.inner.list_vst3_plugins(Empty {}).await?.into_inner();
        Ok(serde_json::from_str(&r.plugins_json)?)
    }

    pub async fn list_adapter_capabilities(
        &mut self,
        args: &ListVst3AdapterCapabilitiesArgs,
    ) -> Result<Vst3AdapterCapabilityList, ApiError> {
        let request_json = serde_json::to_string(args)?;
        let response = self
            .inner
            .list_adapter_capabilities(Vst3AdapterRequest { request_json })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn describe_adapter_capability(
        &mut self,
        args: &DescribeVst3AdapterCapabilityArgs,
    ) -> Result<Vst3AdapterCapabilityDescription, ApiError> {
        let request_json = serde_json::to_string(args)?;
        let response = self
            .inner
            .describe_adapter_capability(Vst3AdapterRequest { request_json })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn call_adapter_capability(
        &mut self,
        args: &CallVst3AdapterCapabilityArgs,
    ) -> Result<Vst3AdapterCallReply, ApiError> {
        let request_json = serde_json::to_string(args)?;
        let request = self.guarded(Vst3AdapterRequest { request_json })?;
        let response = self
            .inner
            .call_adapter_capability(request)
            .await?
            .into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn search_knowledge(
        &mut self,
        args: &humhum_schema::knowledge::SearchKnowledgeArgs,
    ) -> Result<humhum_schema::knowledge::KnowledgeResults, ApiError> {
        let request_json = serde_json::to_string(args)?;
        let reply = self
            .inner
            .search_knowledge(crate::pb::KnowledgeRequest { request_json })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.reply_json)?)
    }

    pub async fn manage_knowledge(
        &mut self,
        action: &humhum_schema::knowledge::KnowledgeAction,
    ) -> Result<humhum_schema::knowledge::KnowledgeResponse, ApiError> {
        let request_json = serde_json::to_string(action)?;
        let reply = self
            .inner
            .manage_knowledge(crate::pb::KnowledgeRequest { request_json })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&reply.reply_json)?)
    }

    pub async fn search_instruments(
        &mut self,
        args: &SearchInstrumentsArgs,
    ) -> Result<InstrumentSearchReply, ApiError> {
        let request_json = serde_json::to_string(args)?;
        let response = self
            .inner
            .search_instruments(Vst3AdapterRequest { request_json })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn probe_instrument(&mut self, args: &humhum_schema::vst3_adapter::ProbeInstrumentArgs)
        -> Result<humhum_schema::vst3_adapter::ProbeInstrumentReply, ApiError>
    {
        let request_json = serde_json::to_string(args)?;
        let request = self.guarded(Vst3AdapterRequest { request_json })?;
        let response = self.inner.probe_instrument(request).await?.into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn load_instruments(&mut self, args:&humhum_schema::vst3_adapter::LoadInstrumentsArgs) -> Result<Vec<InstrumentLoadReply>,ApiError> {
        let request_json = serde_json::to_string(args)?;
        let request = self.guarded(Vst3AdapterRequest { request_json })?;
        let response = self.inner.load_instrument(request).await?.into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn load_instrument(
        &mut self,
        args: &LoadInstrumentArgs,
    ) -> Result<InstrumentLoadReply, ApiError> {
        let request_json = serde_json::to_string(args)?;
        let request = self.guarded(Vst3AdapterRequest { request_json })?;
        let response = self
            .inner
            .load_instrument(request)
            .await?
            .into_inner();
        Ok(serde_json::from_str(&response.reply_json)?)
    }

    pub async fn open_vst3_editor(
        &mut self,
        instance_id: PluginInstanceId,
    ) -> Result<StatusReply, ApiError> {
        let request = self.guarded(Vst3InstanceRequest { instance_id: instance_id.to_string(), param_id: None })?;
        let r = self.inner.open_vst3_editor(request).await?;
        Ok(r.into_inner())
    }

    pub async fn close_vst3_editor(
        &mut self,
        instance_id: PluginInstanceId,
    ) -> Result<StatusReply, ApiError> {
        let request = self.guarded(Vst3InstanceRequest { instance_id: instance_id.to_string(), param_id: None })?;
        let r = self.inner.close_vst3_editor(request).await?;
        Ok(r.into_inner())
    }

    pub async fn sync_vst3_state(
        &mut self,
        instance_id: PluginInstanceId,
    ) -> Result<DecodedCommandReply, ApiError> {
        let request = self.guarded(Vst3InstanceRequest { instance_id: instance_id.to_string(), param_id: None })?;
        let r = self.inner.sync_vst3_state(request)
            .await?
            .into_inner();
        decode_command_reply(r)
    }

    pub async fn desktop_sync_vst3_state(
        &mut self,
        instance_id: PluginInstanceId,
    ) -> Result<DecodedPatchReply, ApiError> {
        let request = self.desktop_guarded(Vst3InstanceRequest { instance_id: instance_id.to_string(), param_id: None })?;
        let r = self.inner.sync_vst3_state(request)
            .await?
            .into_inner();
        decode_patch_reply(r)
    }

    pub async fn list_vst3_parameters(
        &mut self,
        instance_id: PluginInstanceId,
    ) -> Result<Vec<Vst3ParamInfo>, ApiError> {
        self.query_vst3_parameters(instance_id, None).await
    }

    pub async fn query_vst3_parameters(&mut self, instance_id: PluginInstanceId, param_id: Option<u32>) -> Result<Vec<Vst3ParamInfo>, ApiError> {
        let r = self
            .inner
            .list_vst3_parameters(Vst3InstanceRequest {
                instance_id: instance_id.to_string(),
                param_id,
            })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&r.params_json)?)
    }

    pub async fn set_vst3_parameter(
        &mut self,
        instance_id: PluginInstanceId,
        param_index: u32,
        normalized_value: f32,
    ) -> Result<Vst3ParameterWriteReceipt, ApiError> {
        self.write_vst3_parameter(instance_id,param_index,None,normalized_value).await
    }
    pub async fn set_vst3_parameter_by_id(&mut self, instance_id:PluginInstanceId,param_id:u32,normalized_value:f32)->Result<Vst3ParameterWriteReceipt,ApiError>{
        self.write_vst3_parameter(instance_id,0,Some(param_id),normalized_value).await
    }
    pub async fn set_vst3_parameters(&mut self, instance_id: PluginInstanceId, changes: &[humhum_schema::vst3::Vst3ParameterChange])
        -> Result<humhum_schema::vst3::Vst3ParametersReceipt, ApiError> {
        let request = self.guarded(SetVst3ParamRequest {
            instance_id: instance_id.to_string(),
            changes_json: Some(serde_json::to_string(changes)?),
            ..Default::default()
        })?;
        let reply = self.inner.set_vst3_parameter(request).await?.into_inner();
        Ok(humhum_schema::vst3::Vst3ParametersReceipt {
            committed_version: reply.committed_version.map(Into::into),
            observed_parameters: serde_json::from_str(&reply.observed_parameter_json)?,
        })
    }
    async fn write_vst3_parameter(&mut self, instance_id:PluginInstanceId,param_index:u32,param_id:Option<u32>,normalized_value:f32)->Result<Vst3ParameterWriteReceipt,ApiError>{
        let request = self.guarded(SetVst3ParamRequest {
            instance_id: instance_id.to_string(), param_index, param_id, normalized_value,
            changes_json: None,
        })?;
        let reply = self.inner.set_vst3_parameter(request).await?.into_inner();
        let observed_parameter = if reply.observed_parameter_json.is_empty() {
            None
        } else {
            Some(serde_json::from_str(&reply.observed_parameter_json)?)
        };
        Ok(Vst3ParameterWriteReceipt { ok: reply.ok, message: reply.message, observed_parameter, committed_version: reply.committed_version.map(Into::into) })
    }

    pub async fn get_settings(&mut self) -> Result<AppSettingsSnapshot, ApiError> {
        let r = self.inner.get_settings(Empty {}).await?.into_inner();
        Ok(serde_json::from_str(&r.snapshot_json)?)
    }

    pub async fn update_settings(
        &mut self,
        settings: &AppSettings,
    ) -> Result<AppSettingsSnapshot, ApiError> {
        let settings_json = serde_json::to_string(settings)?;
        let r = self
            .inner
            .update_settings(SettingsRequest { settings_json })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&r.snapshot_json)?)
    }

    pub async fn switch_config_dir(
        &mut self,
        new_dir: &str,
    ) -> Result<ConfigMigrationReport, ApiError> {
        let r = self
            .inner
            .switch_config_dir(ConfigDirRequest {
                new_dir: new_dir.to_string(),
            })
            .await?
            .into_inner();
        Ok(serde_json::from_str(&r.report_json)?)
    }
}

pub fn decode_track_issues(json: &str) -> serde_json::Result<Vec<TrackIssue>> {
    if json.is_empty() { Ok(Vec::new()) } else { serde_json::from_str(json) }
}

fn decode_state_response(r: ProjectStateResponse) -> Result<DecodedStateResponse, ApiError> {
    Ok(DecodedStateResponse {
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        state: serde_json::from_str(&r.state_json)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        project_version: r.project_version,
        track_issues: decode_track_issues(&r.track_issues_json)?,
    })
}

fn decode_command_reply(r: CommandReply) -> Result<DecodedCommandReply, ApiError> {
    Ok(DecodedCommandReply {
        warnings: r.warnings,
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        diffs: serde_json::from_str(&r.diff_json)?,
        state: serde_json::from_str(&r.state_json)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        project_version: r.project_version,
        track_issues: decode_track_issues(&r.track_issues_json)?,
    })
}

pub fn decode_patch_reply(r: CommandReply) -> Result<DecodedPatchReply, ApiError> {
    let patch = if r.state_patch_json.is_empty() {
        StatePatch::FullSnapshot {
            state: Box::new(serde_json::from_str::<ProjectState>(&r.state_json)?),
        }
    } else {
        serde_json::from_str(&r.state_patch_json)?
    };
    Ok(DecodedPatchReply {
        warnings: r.warnings,
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        diffs: serde_json::from_str(&r.diff_json)?,
        patch,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        project_version: r.project_version,
        track_issues: decode_track_issues(&r.track_issues_json)?,
    })
}

pub fn decode_branch_patch_reply(r: BranchReply) -> Result<DecodedPatchReply, ApiError> {
    let patch = if r.state_patch_json.is_empty() {
        StatePatch::FullSnapshot {
            state: Box::new(serde_json::from_str::<ProjectState>(&r.state_json)?),
        }
    } else {
        serde_json::from_str(&r.state_patch_json)?
    };
    Ok(DecodedPatchReply {
        warnings: Vec::new(),
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        diffs: serde_json::from_str(&r.diff_json)?,
        patch,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        project_version: r.project_version,
        track_issues: decode_track_issues(&r.track_issues_json)?,
    })
}

fn decode_branch_reply(r: BranchReply) -> Result<DecodedCommandReply, ApiError> {
    Ok(DecodedCommandReply {
        warnings: Vec::new(),
        revision: r.revision,
        active_branch: r.active_branch,
        branches: r.branches,
        diffs: serde_json::from_str(&r.diff_json)?,
        state: serde_json::from_str(&r.state_json)?,
        can_undo: r.can_undo,
        can_redo: r.can_redo,
        pdc_samples: r.pdc_samples,
        project_version: r.project_version,
        track_issues: decode_track_issues(&r.track_issues_json)?,
    })
}
