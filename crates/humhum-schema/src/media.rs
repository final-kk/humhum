use crate::{AudioTelemetry, BeatRange, ClipId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewProjectArgs {
    pub name: String,
    /// New directory relative to the project collection. Defaults to the project name.
    #[serde(skip_serializing_if="Option::is_none")]
    pub directory: Option<String>,
    /// Optional music organization. Omit for an ordinary project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::composition::CompositionModel>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenProjectArgs { pub file_path: String }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeneratedMedia {
    pub generation: crate::project::AudioGeneration,
    pub replace_clip_id: Option<crate::ClipId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportMediaArgs {
    #[serde(default, skip_serializing_if="Option::is_none")]
    #[schemars(skip)]
    pub generated: Option<GeneratedMedia>,
    /// All paths are relative to this scope. Defaults to the active project.
    #[serde(default,skip_serializing_if="MediaScope::is_project")]
    pub scope:MediaScope,
    pub paths: Vec<String>,
    pub start_beat: f64,
    pub target_track_id: Option<TrackId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AudioEventChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_beat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_beat: Option<f64>,
    /// Source position at the visible left edge after trimming, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_start_sec: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_in_ms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_out_ms: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditAudioEvent {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub changes: AudioEventChanges,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CrossfadeEvents {
    pub track_id: TrackId,
    pub left_clip_id: ClipId,
    pub right_clip_id: ClipId,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum RangeAction {
    Delete,
    CopyTo { destination_beat: f64 },
    MoveTo { destination_beat: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditTimelineRange {
    pub track_ids: Vec<TrackId>,
    pub range: BeatRange,
    pub operation: RangeAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BarInsertion {
    /// One-based bar on the original timeline. Insert immediately before it.
    pub at: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossingNotes {
    #[default]
    Preserve,
    Sustain,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertBars {
    pub inserts: Vec<BarInsertion>,
    #[serde(default)]
    pub crossing: CrossingNotes,
    /// Extend a section ending at the insertion point, e.g. append a chorus cadence.
    #[serde(default)]
    pub extend_sections: bool,
    #[serde(default)]
    pub extend_vocals: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelinkAudioMedia {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// Replace every active-branch event referencing the selected event's source.
    pub replacement_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum InspectAudioMedia {
    Fingerprint { clip_id: ClipId },
    MissingInPackage { package_path: String },
    List {
        #[serde(default)] cursor: usize,
        #[serde(default = "media_page_size")] limit: usize,
    },
    Waveform {
        clip_id: ClipId,
        /// Frames are indexed into the source file at its native sample rate.
        #[serde(default)] start_frame: u64,
        #[serde(default)] frame_count: Option<u64>,
        #[serde(default = "waveform_bins")] bins: usize,
    },
}

fn media_page_size() -> usize { 32 }
fn waveform_bins() -> usize { 256 }

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MediaReference { pub track_id: TrackId, pub clip_id: ClipId }

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ProjectMediaSource {
    pub source_path: String,
    pub references: Vec<MediaReference>,
    #[serde(skip_serializing_if = "Option::is_none")] pub channels: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")] pub frames: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioMediaReport {
    Fingerprint { clip_id: ClipId, bytes: u64, sha256: String },
    MissingInPackage { assets: Vec<MissingPackageAsset> },
    List { sources: Vec<ProjectMediaSource>, next_cursor: Option<usize> },
    Waveform {
        clip_id: ClipId, sample_rate: u32, source_frames: u64, start_frame: u64, frame_count: u64,
        /// Signed [minimum, maximum] amplitude over all source channels in each bin.
        extrema: Vec<[f32; 2]>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MissingPackageAsset {
    pub relative_path: String,
    pub clip_name: String,
    #[serde(skip_serializing_if = "Option::is_none")] pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecoverAudioAsset {
    pub package_path: String,
    pub relative_path: String,
    pub replacement_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportMidiArgs {
    /// Single filename only. The host allocates a unique batch under project exports/.
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExportMidiResult {
    pub path: String,
    pub version: crate::ProjectVersion,
    pub tracks: usize,
    pub notes: usize,
    pub channel_events: usize,
    pub ticks_per_quarter: u16,
    pub tempo_points: usize,
    pub meter_points: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Wav24,
    Wav32Float,
    Flac,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav24 | Self::Wav32Float => "wav",
            Self::Flac => "flac",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportAudioArgs {
    /// Single filename only. The host allocates a unique batch under project exports/.
    pub path: String,
    pub format: ExportFormat,
    pub sample_rate: u32,
    pub target_lufs: Option<f32>,
    pub stems: bool,
    pub range: Option<BeatRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExportAudioResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<crate::ProjectVersion>,
    pub path: String,
    pub stems: Vec<String>,
    pub telemetry: AudioTelemetry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_lufs: Option<f32>,
    #[serde(default)]
    pub peak_limited: bool,
    pub normalization_gain_db: f32,
    pub render_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveProjectArgs {
    /// Omit to save the active package. Use a new directory relative to the project collection for Save As.
    pub file_path: Option<String>,
    /// Save As only. Exclude conversations and attachments when true.
    #[serde(default)]
    pub exclude_sessions: bool,
    /// Save As only. Copy finished files from the project-local export folder.
    #[serde(default)]
    pub include_exports: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportHandoffArgs {
    /// Additionally export unprocessed source stems without inserts, sends, automation or mixer settings.
    #[serde(default)]
    pub dry:bool,
}

#[derive(Debug,Default,Clone,Copy,Serialize,Deserialize,JsonSchema,PartialEq,Eq)]
#[serde(rename_all="snake_case")]
pub enum MediaScope {
    #[default]
    Project,
    Import,
}
impl MediaScope{
    pub fn is_project(&self)->bool { *self == Self::Project }
}
