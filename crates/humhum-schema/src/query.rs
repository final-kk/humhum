use crate::{BeatRange, ClipId, SectionId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectFields<T> {
    #[serde(flatten)]
    pub query: T,
    /// Only return these top-level fields, plus identity and paging information.
    pub fields: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct QueryPage {
    /// Maximum items per page (default 256, maximum 1024).
    pub limit: Option<usize>,
    /// Continue the same query on the same project version.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetTrackArgs {
    pub track_id: TrackId,
    /// Include the live graph from this track's input to the master and cue outputs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_monitor_path: bool,
    #[serde(flatten)]
    pub page: QueryPage,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MonitorPath {
    pub input_available: bool,
    pub track_audible: bool,
    pub sample_rate: u32,
    pub graph_latency_samples: usize,
    pub stages: Vec<MonitorStage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MonitorStage {
    pub node_id: crate::DspNodeId,
    pub kind: MonitorStageKind,
    pub owner: Option<TrackId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<crate::PluginInstanceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_stats: Option<MonitorPluginStats>,
    pub latency_samples: usize,
    pub cumulative_latency_samples: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue_output_pair: Option<u16>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub inputs: Vec<MonitorConnection>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct MonitorPluginStats {
    pub reported_latency_samples: u32,
    pub missed_blocks: u64,
    pub late_blocks: u64,
    pub worker_faults: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MonitorStageKind {
    AudioInput,
    Instrument,
    Vst3Instrument,
    Vst3Effect,
    Equalizer,
    Compressor,
    Limiter,
    Gain,
    Fader,
    Send,
    Reverb,
    DelayCompensation,
    PluginAuxOutput,
    Bus,
    Master,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MonitorConnection {
    pub from: crate::DspNodeId,
    pub input_bus: u16,
    pub gain_l: f32,
    pub gain_r: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetClipArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// Absolute project beats. Notes match on overlap, expression and channel events by position.
    pub beat_range: Option<BeatRange>,
    #[serde(flatten)]
    pub page: QueryPage,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QueryNotesArgs {
    pub section_id: Option<SectionId>,
    /// Absolute half-open beat range. Overrides section_id when both are supplied.
    pub beat_range: Option<BeatRange>,
    pub track_ids: Option<Vec<TrackId>>,
    #[serde(flatten)]
    pub page: QueryPage,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InspectComposition {
    /// Limit to one occurrence. Omit for project-wide relations and dependencies.
    pub clip_id: Option<ClipId>,
    /// Include stored source and parameters for the selected occurrence.
    #[serde(default)]
    pub source: bool,
    /// Include resolved note events with their section and harmony at the onset.
    #[serde(default)]
    pub performance: bool,
    #[serde(flatten)]
    pub page: QueryPage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tool", content = "args", rename_all = "snake_case")]
pub enum ProjectQuery {
    InspectComposition(InspectComposition),
    GetProjectOverview(QueryPage),
    GetAudioRouting(QueryPage),
    GetTrack(GetTrackArgs),
    GetClip(GetClipArgs),
    QueryNotes(QueryNotesArgs),
}

impl ProjectQuery {
    pub fn page_mut(&mut self) -> &mut QueryPage {
        match self {
            Self::GetProjectOverview(page) | Self::GetAudioRouting(page) => page,
            Self::GetTrack(args) => &mut args.page,
            Self::GetClip(args) => &mut args.page,
            Self::InspectComposition(args) => &mut args.page,
            Self::QueryNotes(args) => &mut args.page,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", content = "args", rename_all = "snake_case")]
pub enum ProjectReceiptAction {
    Handoff{dry:bool},
    Operation {
        key:String,
        intent:serde_json::Value,
        submit:Option<Box<EditSubmission>>,
    },
    New(crate::media::NewProjectArgs),
    Open(crate::media::OpenProjectArgs),
    Import(crate::media::ImportMediaArgs),
    Undo,
    Redo,
    Branch(crate::BranchCommand),
    CapturePlugin(crate::PluginInstanceId),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EditSubmission {
    pub version:crate::ProjectVersion,
    pub command:crate::Command,
    pub steps: Vec<serde_json::Value>,
}
