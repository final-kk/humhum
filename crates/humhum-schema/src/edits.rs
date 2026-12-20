use crate::project::NoteInput;
use crate::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetGlobalContextArgs {
    pub name: Option<String>,
    /// Replaces the complete tempo map. Authored BPM uses up to three decimal places, truncated toward zero.
    #[schemars(range(min = 20.0, max = 300.0))]
    pub bpm: Option<f64>,
    pub tempo_map: Option<Vec<TempoPoint>>,
    /// Replace the entire meter map. Start at beat 0 and order points by strictly increasing
    /// absolute quarter-note beats. Numerators must be positive and denominators powers of two.
    /// Use either this map or the beat-zero shorthand below.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_signatures: Option<Vec<TimeSignaturePoint>>,
    /// Update the beat-zero numerator, preserving later changes.
    pub numerator: Option<u8>,
    /// Update the beat-zero denominator, preserving later changes.
    pub denominator: Option<u8>,
    pub key_root_pitch_class: Option<u8>,
    pub key_mode: Option<ScaleMode>,
    /// Omit to preserve the saved region, pass null to clear it.
    #[serde(
        default,
        deserialize_with = "present_loop",
        skip_serializing_if = "Option::is_none"
    )]
    pub loop_region: Option<Option<BeatRange>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChordInput {
    pub start_beat: f64,
    pub duration_beats: f64,
    pub root_pitch_class: u8,
    pub quality: ChordQuality,
    pub bass_pitch_class: Option<u8>,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditChordsArgs {
    Upsert {
        chord_id: Option<ChordEventId>,
        chord: ChordInput,
    },
    Remove {
        chord_id: ChordEventId,
    },
    ReplaceRange {
        range: BeatRange,
        chords: Vec<ChordInput>,
    },
    ReplaceAll {
        chords: Vec<ChordInput>,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddSectionArgs {
    pub name: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddTrackArgs {
    pub name: String,
    pub kind: TrackKind,
    pub preset: Option<NativeSynthPreset>,
    pub profile_id: Option<String>,
    /// Omit for automatic instrument colors, or supply a manual #RRGGBB color.
    pub color: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum WriteNotesInput {
    Existing(ReplaceNotesArgs),
    New(NewClipNotes),
}
/// A full note, or [pitch, local start beats, duration beats, MIDI velocity 1..127].
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum NoteEntry {
    Object(NoteInput),
    Row(u8, f64, f64, u8),
}

impl NoteEntry {
    pub fn expand(self) -> Result<NoteInput, String> {
        match self {
            Self::Object(note) => Ok(note),
            Self::Row(pitch, start_beat, duration_beats, v @ 1..=127) => Ok(NoteInput {
                id: None, pitch, start_beat, duration_beats, velocity: f32::from(v) / 127.,
                channel: 1, articulation: None, humanize_offset_ms: None, performance: None,
            }),
            Self::Row(..) => Err("compact note velocity must be 1..127".into()),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteSelection {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub select: NoteFilter,
    pub set: NoteFields,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteFilter {
    pub pitch: Option<u8>,
    pub channel: Option<u8>,
    pub start_beat: Option<f64>,
    /// Select by onset in a clip-local half-open range.
    pub range: Option<BeatRange>,
    pub note_ids: Option<Vec<NoteId>>,
    pub all: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteFields {
    pub pitch: Option<u8>,
    pub channel: Option<u8>,
    pub start_beat: Option<f64>,
    pub duration_beats: Option<f64>,
    pub velocity: Option<f32>,
    pub velocity_midi: Option<u8>,
    pub transpose: Option<i16>,
    pub shift_beats: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PatchNotesInput {
    ById(crate::command::PatchNotesArgs),
    BySelection(NoteSelection),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewClipNotes {
    pub track_id: String,
    pub clip_name: Option<String>,
    pub clip_start_beat: Option<f64>,
    pub clip_duration_beats: Option<f64>,
    pub notes: Vec<NoteEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetExpressionCurveArgs {
    pub action: CurveAction,
    pub range: Option<BeatRange>,
    pub track_id: String,
    pub clip_id: String,
    pub lane: ExpressionLane,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EditMidiEvents {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    #[serde(flatten)]
    pub edit: MidiEventEdit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum MidiEventEdit {
    /// Replace only this controller. Points are [local beat, value]. Omit range for the entire lane.
    ReplaceCc { channel: u8, cc: u8, range: Option<BeatRange>, points: Vec<(f64, u8)> },
    ReplaceRange { range: BeatRange, events: Vec<project::MidiChannelEvent> },
    ReplaceAll { events: Vec<project::MidiChannelEvent> },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditConstraintArgs {
    Upsert { constraint: ConstraintInput },
    Remove { constraint_id: ConstraintId },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConstraintInput {
    BassFollowChordRoot {
        id: Option<ConstraintId>,
        track_id: TrackId,
        octave: i8,
        rhythm_step_beats: f64,
    },
    RegisterAvoidance {
        id: Option<ConstraintId>,
        target_track_id: TrackId,
        reference_track_id: TrackId,
        min_semitone_gap: u8,
    },
}
impl ConstraintInput {
    pub fn into_constraint(self) -> CrossTrackConstraint {
        match self {
            Self::BassFollowChordRoot {
                id,
                track_id,
                octave,
                rhythm_step_beats,
            } => CrossTrackConstraint::BassFollowChordRoot {
                id: id.unwrap_or_default(),
                track_id,
                octave,
                rhythm_step_beats,
            },
            Self::RegisterAvoidance {
                id,
                target_track_id,
                reference_track_id,
                min_semitone_gap,
            } => CrossTrackConstraint::RegisterAvoidance {
                id: id.unwrap_or_default(),
                target_track_id,
                reference_track_id,
                min_semitone_gap,
            },
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMixerArgs {
    /// A track ID or "master".
    pub target: String,
    pub gain_delta_db: Option<f32>,
    pub volume_db: Option<f32>,
    pub pan: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// A bus ID or "master" to route directly to the master output.
    pub output_bus_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditSendArgs {
    Upsert {
        track_id: TrackId,
        target_bus: TrackId,
        gain_db: Option<f32>,
        gain_delta_db: Option<f32>,
        pre_fader: Option<bool>,
    },
    Remove {
        track_id: TrackId,
        target_bus: TrackId,
    },
    ReplaceAll {
        track_id: TrackId,
        sends: Vec<SendRoute>,
    },
}
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplaceNotesArgs {
    pub track_id: String,
    pub clip_id: String,
    pub notes: Vec<NoteEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditTool {
    SetGlobalContext,
    EditChords,
    AddTrack,
    EditArrangement,
    EditComposition,
    PublishProgram,
    PatchNotes,
    WriteNotes,
    ReplaceNotes,
    DeleteNotes,
    SetTrackProfile,
    SetTrackInput,
    EditAudioRoute,
    EditTakeComp,
    SetTrackSource,
    SetExpressionCurve,
    EditMidiEvents,
    EditConstraint,
    UpdateMixer,
    EditSend,
    SetAutomationLane,
    EditEffectChain,
    UpdateEffect,
    SubmitVocalScore,
    EditVocalScore,
    InsertFromReference,
}

impl std::str::FromStr for EditTool {
    type Err = serde::de::value::Error;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::IntoDeserializer::into_deserializer(name))
    }
}

impl EditTool {
    pub fn name(self) -> &'static str {
        match self {
            Self::SetGlobalContext => "set_global_context",
            Self::EditChords => "edit_chords",
            Self::AddTrack => "add_track",
            Self::PublishProgram => "publish_program",
            Self::EditComposition => "edit_composition",
            Self::EditArrangement => "edit_arrangement",
            Self::PatchNotes => "patch_notes",
            Self::WriteNotes => "write_notes",
            Self::DeleteNotes => "delete_notes",
            Self::ReplaceNotes => "replace_notes",
            Self::SetTrackSource => "set_track_source",
            Self::SetTrackProfile => "set_track_profile",
            Self::SetTrackInput => "set_track_input",
            Self::EditAudioRoute => "edit_audio_route",
            Self::EditTakeComp => "edit_take_comp",
            Self::SetExpressionCurve => "set_expression_curve",
            Self::EditMidiEvents => "edit_midi_events",
            Self::EditConstraint => "edit_constraint",
            Self::UpdateMixer => "update_mixer",
            Self::EditSend => "edit_send",
            Self::SetAutomationLane => "set_automation_lane",
            Self::EditEffectChain => "edit_effect_chain",
            Self::UpdateEffect => "update_effect",
            Self::SubmitVocalScore => "submit_vocal_score",
            Self::EditVocalScore => "edit_vocal_score",
            Self::InsertFromReference => "insert_from_reference",
        }
    }
}

/// An edit uses the tool's ordinary argument object. ID fields can reference
/// earlier steps in this group with "$alias".
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditStep {
    pub tool: EditTool,
    pub args: serde_json::Map<String, serde_json::Value>,
    #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditGroup {
    pub summary: String,
    #[schemars(length(min = 1, max = 1024))]
    pub steps: Vec<EditStep>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyProjectEdits {
    /// Stable key for this logical edit. Reuse with identical steps after a lost response.
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub operation_id: Option<String>,
    /// Return the version-bound diff without committing any steps.
    #[serde(default)]
    pub preview: bool,
    /// Measure the proposed edit on this excerpt without committing. Requires preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audition_range: Option<BeatRange>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    #[schemars(length(min = 1, max = 1024))]
    pub steps: Vec<EditStep>,
}

/// Structural edits on existing arrangement entities.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArrangementEdit {
    DuplicateTracks(crate::duplicate::DuplicateTracks),
    InsertBars(crate::media::InsertBars),
    EditAudioEvent(crate::media::EditAudioEvent),
    CrossfadeEvents(crate::media::CrossfadeEvents),
    EditTimelineRange(crate::media::EditTimelineRange),
    RelinkAudioMedia(crate::media::RelinkAudioMedia),
    AddSection(AddSectionArgs),
    DeleteSection {
        section_id: SectionId,
    },
    UpdateTrackMeta {
        track_id: TrackId,
        name: Option<String>,
        color: Option<String>,
    },
    DeleteTrack {
        track_id: TrackId,
    },
    MoveClip {
        target_track_id: Option<TrackId>,
        track_id: TrackId,
        clip_id: ClipId,
        start_beat: Option<f64>,
        duration_beats: Option<f64>,
    },
    RenameClip {
        track_id: TrackId,
        clip_id: ClipId,
        name: String,
    },
    SetClipMuted {
        track_id: TrackId,
        clip_id: ClipId,
        muted: bool,
    },
    SplitClip {
        track_id: TrackId,
        clip_id: ClipId,
        split_beat: f64,
    },
    DeleteClip {
        track_id: TrackId,
        clip_id: ClipId,
    },
    UpdateSection {
        section: SectionMarker,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Vst3SelectorArgs {
    /// Short plugin ID from list_vst3_plugins, or a display name that uniquely matches an installed component.
    pub plugin_id: Option<String>,
    pub plugin_name: Option<String>,
    /// Full VST3 component CID.
    pub class_id: Option<String>,
    /// Select by full installation fingerprint.
    pub installation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditEffectChainArgs {
    Insert {
        target: String,
        effect: EffectSpec,
        before_node_id: Option<DspNodeId>,
        enabled: Option<bool>,
    },
    Remove {
        target: String,
        node_id: DspNodeId,
    },
    Move {
        target: String,
        node_id: DspNodeId,
        before_node_id: Option<DspNodeId>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateEffectArgs {
    pub target: String,
    pub node_id: DspNodeId,
    pub enabled: Option<bool>,
    pub params: Option<EffectFields>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteNotesArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub note_ids: Vec<NoteId>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EffectFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attack_ms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_ms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knee_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub makeup_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lookahead_samples: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub damping: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wet: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_delay_ms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bands: Option<[EqBand; 4]>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EffectSpec {
    ExternalVst3(Vst3SelectorArgs),
    Gain {
        #[serde(skip_serializing_if = "Option::is_none")]
        gain_db: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pan: Option<f32>,
    },
    Compressor {
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold_db: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        ratio: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        attack_ms: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        release_ms: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        knee_db: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        makeup_db: Option<f32>,
    },
    Limiter {
        #[serde(skip_serializing_if = "Option::is_none")]
        ceiling_db: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        release_ms: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        lookahead_samples: Option<u32>,
    },
    Reverb {
        #[serde(skip_serializing_if = "Option::is_none")]
        room_size: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        damping: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        wet: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        dry: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pre_delay_ms: Option<f32>,
    },
    ParametricEq {
        #[serde(skip_serializing_if = "Option::is_none")]
        bands: Option<[EqBand; 4]>,
    },
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveAction {
    ReplaceAll,
    ReplaceRange,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditAutomationArgs {
    pub action: CurveAction,
    pub range: Option<BeatRange>,
    pub lane: automation::AutomationLane,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTrackSourceArgs {
    pub track_id: TrackId,
    pub source: TrackSourceInput,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackSourceInput {
    NativeSynth {
        preset: NativeSynthPreset,
    },
    Plugin {
        #[serde(flatten)]
        selector: Vst3SelectorArgs,
        profile_id: Option<String>,
    },
    Instrument {
        /// Short instrument ID from search_instruments.
        id: String,
    },
    Vocal {
        voice: vocal::VocalVoice,
    },
    None,
    AudioPlayer,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginEditorArgs {
    pub instance_id: PluginInstanceId,
    pub open: bool,
}

fn present_loop<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<Option<BeatRange>>, D::Error> {
    Option::<BeatRange>::deserialize(de).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentTransport {
    Play,
    Pause,
    Stop,
    Seek {
        beat: f64,
    },
    SetLoop {
        enabled: bool,
    },
    SetMetronome {
        enabled: bool,
    },
    TestTone {
        duration_ms: u32,
    },
    Panic,
    AuditionNote {
        track_id: TrackId,
        pitch: u8,
        velocity: f32,
        duration_ms: u32,
    },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportControlArgs {
    pub command: AgentTransport,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlannedGroup {
    pub commands: Vec<Command>,
    pub results: Vec<serde_json::Value>,
}
