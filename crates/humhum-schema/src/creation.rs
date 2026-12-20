use crate::{BeatRange, ClipId, Command, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SampleMode {
    OneShot,
    Gate,
    Loop,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JamAction {
    Start { start_beat: f64 },
    Prepare,
    Key { pitch: u8, velocity: u8 },
    Stop,
    Read,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct JamRequest {
    pub id: u32,
    pub action: JamAction,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct JamEvent {
    pub frame: u32,
    /// 0 = melody, 1 = bass, 2 = drum kit. Zero velocity releases the key.
    pub lane: u8,
    pub pitch: u8,
    pub velocity: u8,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct JamReport {
    pub active: bool,
    pub bar: u32,
    pub repeated_bars: u32,
    pub frame: u32,
    pub sample_rate: u32,
    pub full: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<JamEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SampleZone {
    pub id: ClipId,
    pub file_path: String,
    pub root: u8,
    pub low: u8,
    pub high: u8,
    pub min_velocity: u8,
    pub max_velocity: u8,
    pub start_frame: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_frame: Option<u64>,
    pub mode: SampleMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SampleInstrument {
    pub zones: Vec<SampleZone>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WarpAnchor {
    pub frame: u64,
    pub beat: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioWarp {
    pub source_rate: u32,
    pub semitones: f32,
    /// Visible start on the original warp timeline after a non-destructive trim.
    #[serde(default)]
    pub offset_beats: f64,
    pub anchors: Vec<WarpAnchor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrangementPart {
    Piano,
    Bass,
    Drums,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArrangementRequest {
    pub range: BeatRange,
    pub parts: Vec<ArrangementPart>,
    pub seed: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ArrangementCandidate {
    pub name: String,
    pub command: Command,
    pub first_track: TrackId,
    pub first_clip: ClipId,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct HummedNote {
    pub pitch: u8,
    pub start_sec: f64,
    pub end_sec: f64,
    pub confidence: f32,
    pub velocity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrumSettings {
    pub seed: u32,
    pub density: f32,
    pub intensity: f32,
    pub swing: f32,
    pub fills: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrumRecipe {
    pub settings: DrumSettings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_pitches: Vec<u8>,
    /// Half-open beat ranges relative to the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_ranges: Vec<BeatRange>,
}

impl DrumRecipe {
    pub fn protects(&self, pitch: u8, beat: f64) -> bool {
        self.locked_pitches.contains(&pitch)
            || self
                .locked_ranges
                .iter()
                .any(|r| (r.start_beat..r.end_beat).contains(&beat))
    }
}
