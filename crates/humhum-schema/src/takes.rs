use crate::{BeatRange, Clip, ClipId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RecordingOptions {
    /// Bars of audible count-in before the transport starts.
    pub count_in_bars: u8,
    /// Beats of existing arrangement to play before entering the recording range.
    pub preroll_beats: f64,
    pub punch: Option<BeatRange>,
    /// Repeat this half-open interval and keep each pass as a separate take.
    pub cycle: Option<BeatRange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TakeGroup {
    pub id: ClipId,
    pub track_id: TrackId,
    pub takes: Vec<Clip>,
    pub comp: Vec<CompSegment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompSegment {
    pub clip_id: ClipId,
    /// Timeline descendants made by cutting this comp event. Copies are independent events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ClipId>,
    pub selection: TakeSelection,
}

impl CompSegment {
    pub fn owns(&self, id: ClipId) -> bool {
        self.clip_id == id || self.children.contains(&id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TakeSelection {
    pub take_id: ClipId,
    /// Absolute project beats.
    pub range: BeatRange,
    /// Duration of the incoming overlap. Both source recordings must cover the overlap.
    #[serde(default)]
    pub crossfade_ms: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EditTakeComp {
    pub group_id: ClipId,
    #[serde(flatten)]
    pub edit: CompEdit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CompEdit {
    Select { selection: TakeSelection },
    ReplaceAll { selections: Vec<TakeSelection> },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RangeAudition {
    pub range: BeatRange,
    pub source: AuditionSource,
    /// Include the stereo preview waveform for an audio-capable client. Up to eight seconds.
    #[serde(default)]
    pub include_audio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AuditionSource {
    Mix,
    History {
        target: crate::history::HistoryTarget,
    },
    Take {
        group_id: ClipId,
        take_id: ClipId,
        #[serde(default)]
        solo: bool,
    },
    Comp {
        group_id: ClipId,
        #[serde(default)]
        solo: bool,
    },
}
