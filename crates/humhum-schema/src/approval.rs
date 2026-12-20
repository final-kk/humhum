//! Computed against the exact pre-approval project and candidate. Counts cover the
//! entire edit even when individual rows have been omitted.
use crate::TimeSignaturePoint;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApprovalReview {
    pub track_count: usize,
    pub tracks: Vec<TrackReview>,
    pub notes: NoteCounts,
    pub added_tracks: usize,
    pub removed_tracks: usize,
    pub clip_count: usize,
    pub added_clips: usize,
    pub removed_clips: usize,
    pub lyric_clips: usize,
    pub lost_bindings: usize,
    pub controllers: usize,
    pub sources: usize,
    pub mixers: usize,
    pub effects: usize,
    pub routing: bool,
    pub automation: bool,
    pub structure: bool,
    pub master: bool,
    pub shared: bool,
    pub shared_buses: Vec<String>,
    /// Notes losing performance, articulation or microtiming.
    pub removed_expression: usize,
    /// Automation lanes no longer present.
    pub removed_automation: usize,
    pub chords: Vec<ChordReview>,
    pub chord_count: usize,
    /// Original meter map. All beat offsets in the review are absolute.
    pub meter: Vec<TimeSignaturePoint>,
    /// Resolved events after constraints, separate from the stored note edits.
    pub played: PlayedCounts,
    pub global: Vec<GlobalChange>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GlobalChange {
    ProjectName,
    Constraints,
    Takes,
    FrozenOutputs,
    Composition,
    SampleRate,
    Tempo,
    Meter,
    Key,
    Sections,
    LoopRegion,
    ProjectEnd,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteCounts {
    /// Count each edited note once. Field counts can overlap on an updated note.
    pub total: usize,
    pub added: usize,
    pub removed: usize,
    pub pitch: usize,
    pub velocity: usize,
    pub timing: usize,
    pub expression: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlayedCounts {
    pub added: usize,
    pub removed: usize,
    pub pitches: usize,
    pub onsets: usize,
    pub durations: usize,
    pub velocities: usize,
    pub expression: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewChange {
    Added,
    Removed,
    #[default]
    Updated,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackReview {
    pub name: String,
    pub change: ReviewChange,
    pub structure: bool,
    pub notes: NoteCounts,
    pub clips: Vec<ClipReview>,
    pub mixer: bool,
    pub effects: bool,
    pub source: bool,
    pub routing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipReview {
    pub name: String,
    pub change: ReviewChange,
    pub structure: bool,
    pub start_beat: f64,
    pub notes: NoteCounts,
    pub edits: Vec<NoteEdit>,
    pub vocal: bool,
    pub lost_bindings: usize,
    pub controllers: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoteEdit {
    pub before: Option<ReviewNote>,
    pub after: Option<ReviewNote>,
    pub expression: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewNote {
    pub beat: f64,
    pub duration: f64,
    pub pitch: u8,
    pub velocity: f32,
    pub channel: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChordReview {
    pub before: Option<String>,
    pub after: Option<String>,
    pub beat: f64,
}
