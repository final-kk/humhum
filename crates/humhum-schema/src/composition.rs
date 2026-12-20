//! Versioned with the project. Programs are inert text until explicitly evaluated in
//! the isolated script worker. Playback always consumes ordinary clip events.
use crate::{ClipId, NoteId, SectionId, SemanticNote, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompositionModel {
    #[default]
    Score,
    Linked,
    Procedural,
    Layered,
    Merge,
}

impl CompositionModel {
    pub fn operations(self) -> &'static [&'static str] {
        match self {
            Self::Score => &["transform", "capture", "bake"],
            Self::Linked => &["bind", "refresh", "bake"],
            Self::Procedural => &["bake"],
            Self::Layered => &["capture", "record_layer", "set_layer", "remove_layer", "rebase", "bake"],
            Self::Merge => &["capture", "rebase", "bake"],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntentStrategy {
    Off,
    #[default]
    Context,
    Active,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Composition {
    pub model: CompositionModel,
    pub intent: IntentStrategy,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub phrases: BTreeMap<ClipId, Phrase>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Phrase {
    /// Clip identity at the start of the lineage. The map key identifies the occurrence.
    pub origin: ClipId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base: Vec<SemanticNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<ClipId, BTreeMap<NoteId, NoteId>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<Program>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub name: String,
    pub enabled: bool,
    pub relative: bool,
    pub before: Vec<SemanticNote>,
    pub after: Vec<SemanticNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub source: String,
    pub seed: u32,
    pub revision: u32,
    pub inputs: Vec<ClipId>,
    pub parameters: BTreeMap<String, f64>,
    pub input_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "follow", rename_all = "snake_case", deny_unknown_fields)]
pub enum Link {
    /// An empty selection means every onset. MIDI pitch class is relative to chord bass.
    Harmony {
        #[serde(default)]
        semitones: i16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        note_ids: Vec<NoteId>,
    },
    /// Assign simultaneous notes from low to high in closed position. Zero means root position.
    Voicing {
        #[serde(default)]
        inversion: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        note_ids: Vec<NoteId>,
    },
    Section {
        section_id: SectionId,
        offset_beats: f64,
    },
    Phrase {
        source_clip_id: ClipId,
        #[serde(default)]
        transpose: i16,
        fields: Vec<FollowField>,
    },
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FollowField {
    Pitch,
    Velocity,
    Timing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    #[default]
    Report,
    Manual,
    Generated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditComposition {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub operation: Operation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    /// Score edits only the current occurrence. Timing is clip local in quarter notes.
    Transform {
        #[serde(default)]
        transpose: i16,
        #[serde(default)]
        shift_beats: f64,
        #[serde(default)]
        velocity_delta: i16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        note_ids: Vec<NoteId>,
    },
    /// Establish a common baseline for future layers or a three-way merge.
    Capture {
        origin: Option<ClipId>,
    },
    /// Declare the complete set of explicit links. Pass [] to detach.
    Bind {
        links: Vec<Link>,
    },
    Refresh,
    /// Save differences between the last realized layers and current manual work.
    RecordLayer {
        name: String,
        #[serde(default)]
        relative: bool,
    },
    SetLayer {
        name: String,
        enabled: Option<bool>,
        index: Option<usize>,
    },
    /// Reconcile a proposed clip with the captured base and current edits.
    Rebase {
        /// For simultaneous voices with new IDs, explicitly pair lowest to highest.
        #[serde(default)]
        ascending_voices: bool,
        /// Merge only. Map contiguous same-pitch subdivisions occupying the same span.
        #[serde(default)]
        match_fragments: bool,
        source_clip_id: ClipId,
        #[serde(default)]
        resolution: Resolution,
    },
    /// Delete a layer and re-evaluate remaining layers, failing if dependencies break.
    RemoveLayer {
        name: String,
    },
    /// Bake current music, removing this occurrence's links or generation record.
    Bake,
}

/// The controller pairs a checked worker result with the source and explicit inputs.
/// Never deserialize an executable closure or run project text when loading a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Realization {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub program: Program,
    pub notes: Vec<SemanticNote>,
    #[serde(default)]
    pub replace_manual: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeneratedEvent {
    pub key: String,
    pub pitch: u8,
    pub start: f64,
    pub duration: f64,
    pub velocity: u8,
    pub channel: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishProgram {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub program: Program,
    pub events: Vec<GeneratedEvent>,
    pub replace_manual: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunGenerator {
    pub clip_id: ClipId,
    /// TypeScript function body. Omit to explicitly rerun the stored source.
    pub code: Option<String>,
    /// Pure session library helpers copied into the saved program. Only with code.
    pub include: Option<Vec<String>>,
    pub input_clip_ids: Option<Vec<ClipId>>,
    pub parameters: Option<BTreeMap<String, f64>>,
    pub seed: Option<u32>,
    pub preview: Option<bool>,
    pub replace_manual: Option<bool>,
}
