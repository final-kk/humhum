use crate::{BeatRange, ClipId, NoteId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Copy, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NoteField {
    Pitch,
    Velocity,
    Timing,
    Channel,
    Performance,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NoteRegion {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub range: BeatRange,
    pub note_ids: Vec<NoteId>,
    pub fields: Vec<NoteField>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EditScope {
    pub editable: Option<NoteRegion>,
    #[serde(default)]
    pub locked: Vec<NoteRegion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditionVariant {
    pub name: String,
    /// One MIDI pitch per selected onset, sorted by start, pitch and note ID.
    pub pitches: Option<Vec<u8>>,
    pub transform: Option<Variation>,
    /// Temporary voice or level overrides, never applied when adopting notes. Identical overrides
    /// across all melodic versions also apply to the original for a consistent comparison.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix: Vec<TrialTrack>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Variation {
    Transpose {
        semitones: i16,
    },
    Invert {
        axis: u8,
    },
    Retrograde,
    Stretch {
        factor: f64,
    },
    Motif {
        seed: u32,
        radius: u8,
        low: u8,
        high: u8,
        #[serde(default)]
        preserve_downbeats: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadNoteCandidates {
    /// A group UUID or its unique first eight hexadecimal characters on the current branch.
    pub candidate_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateRef {
    pub candidate_id: uuid::Uuid,
    /// Zero-based index into entries, including the reference at index zero.
    pub index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteCandidates {
    /// Continue a rendered version without committing it. Use the same track, clip and range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<CandidateRef>,
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// Project beats. Only fully contained notes are eligible.
    pub range: BeatRange,
    #[serde(default)]
    pub note_ids: Vec<NoteId>,
    /// Include context on both sides. Defaults to one bar in 4/4.
    pub audition_range: Option<BeatRange>,
    #[serde(default)]
    pub solo: bool,
    #[schemars(length(min = 1, max = 8))]
    pub variants: Vec<AuditionVariant>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrialTrack {
    pub track_id: TrackId,
    pub voice: Option<crate::vocal::VocalVoice>,
    pub gain_delta_db: Option<f32>,
    pub muted: Option<bool>,
}
