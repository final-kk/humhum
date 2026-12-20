use crate::ids::{
    ChordEventId, ClipId, ConstraintId, DspNodeId, NoteId, PluginInstanceId, SectionId, TrackId,
};
use crate::project::{
    BeatRange, ChordEvent, Clip, CrossTrackConstraint, DspSlot, ExpressionLane, KeySignature,
    MixerChannel, SectionMarker, SemanticNote, SendRoute, SoundSource, TempoPoint,
    TimeSignaturePoint, TrackKind,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotePatch {
    pub note_id: NoteId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<u8>,
    /// Start position relative to the clip, in beats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_beat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_beats: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchNotesArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub patches: Vec<NotePatch>,
}

impl PatchNotesArgs {
    pub fn into_command(self) -> Command {
        Command::PatchNotes {
            track_id: self.track_id,
            clip_id: self.clip_id,
            patches: self.patches,
        }
    }
}

/// Strongly-typed CQRS write command mutating `ProjectState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    StartComposition {
        model: crate::composition::CompositionModel,
        intent: crate::composition::IntentStrategy,
    },
    EditComposition(Box<crate::composition::EditComposition>),
    RealizeProgram(Box<crate::composition::Realization>),
    InsertBars(crate::media::InsertBars),
    SetAudioWarp {track_id:TrackId, clip_id:ClipId, warp:Option<crate::creation::AudioWarp>,
        #[serde(default,skip_serializing_if="Option::is_none")] duration_beats:Option<f64>},
    SetDrumRecipe { track_id: TrackId, clip_id: ClipId, recipe: crate::creation::DrumRecipe },
    EditAudioRoute(crate::routing::EditAudioRoute),
    AddRecordedTakes { group: crate::takes::TakeGroup },
    EditTakeComp { operation_id: ClipId, edit: crate::takes::EditTakeComp },
    EditAudioEvent(crate::media::EditAudioEvent),
    CrossfadeEvents(crate::media::CrossfadeEvents),
    EditTimelineRange {
        operation_id: ClipId,
        edit: crate::media::EditTimelineRange,
    },
    RelinkAudioMedia(crate::media::RelinkAudioMedia),
    SetProjectMeta {
        name: String,
    },
    ImportMidiTempo {
        events: Vec<crate::project::MidiTempoEvent>,
    },
    SetTempo {
        tempo_map: Vec<TempoPoint>,
    },
    SetTimeSignature {
        time_signatures: Vec<TimeSignaturePoint>,
    },
    SetKeySignature {
        key_signature: KeySignature,
    },
    SetLoopRegion {
        loop_region: Option<BeatRange>,
    },
    SetProjectEnd {
        project_end_beat: Option<f64>,
    },
    UpsertSection {
        section: SectionMarker,
    },
    DeleteSection {
        section_id: SectionId,
    },
    UpsertChord {
        chord: ChordEvent,
    },
    DeleteChord {
        chord_id: ChordEventId,
    },
    DuplicateTracks { operation_id: TrackId, edit: crate::duplicate::DuplicateTracks },
    AddTrack {
        track_id: TrackId,
        name: String,
        color: Option<String>,
        kind: TrackKind,
        source: SoundSource,
        profile_id: Option<String>,
    },
    UpdateTrackMeta {
        track_id: TrackId,
        name: Option<String>,
        color: Option<String>,
    },
    AssignTrackColors {
        track_ids: Vec<TrackId>,
        by_order: bool,
        preserve_manual: bool,
    },
    UpdateTrackMixer {
        track_id: TrackId,
        mixer: MixerChannel,
    },
    UpdateMasterBus {
        volume_db: Option<f32>,
        dsp_chain: Option<Vec<DspSlot>>,
    },
    SetTrackSource {
        track_id: TrackId,
        source: SoundSource,
    },
    SetTrackInput(crate::device::SetTrackInputArgs),
    SetTrackProfile {
        track_id: TrackId,
        profile_id: Option<String>,
    },
    SetTrackSends {
        track_id: TrackId,
        sends: Vec<SendRoute>,
    },
    DeleteTrack {
        track_id: TrackId,
    },
    InsertDspSlot {
        track_id: TrackId,
        index: Option<usize>,
        slot: DspSlot,
    },
    UpdateDspSlot {
        track_id: TrackId,
        slot: DspSlot,
    },
    RemoveDspSlot {
        track_id: TrackId,
        node_id: DspNodeId,
    },
    ReorderDspChain {
        track_id: TrackId,
        ordered_node_ids: Vec<DspNodeId>,
    },
    AddClip {
        track_id: TrackId,
        clip: Clip,
    },
    MoveResizeClip {
        track_id: TrackId,
        clip_id: ClipId,
        start_beat: f64,
        duration_beats: f64,
    },
    TransferClip {
        track_id: TrackId,
        clip_id: ClipId,
        target_track_id: TrackId,
        start_beat: f64,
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
        right_clip_id: ClipId,
    },
    DeleteClip {
        track_id: TrackId,
        clip_id: ClipId,
    },
    InsertNotes { track_id: TrackId, clip_id: ClipId, notes: Vec<SemanticNote> },
    ReplaceNotes { track_id: TrackId, clip_id: ClipId, notes: Vec<SemanticNote> },
    UpsertNotes {
        track_id: TrackId,
        clip_id: ClipId,
        notes: Vec<SemanticNote>,
    },
    PatchNotes {
        track_id: TrackId,
        clip_id: ClipId,
        patches: Vec<NotePatch>,
    },
    DeleteNotes {
        track_id: TrackId,
        clip_id: ClipId,
        note_ids: Vec<NoteId>,
    },
    SetExpressionLane {
        track_id: TrackId,
        clip_id: ClipId,
        lane: ExpressionLane,
    },
    EditMidiEvents(crate::edits::EditMidiEvents),
    SubmitVocalScore(crate::vocal::SubmitVocalScore),
    ApplyVocalEdits(crate::vocal::VocalEdits),
    UpsertConstraint {
        constraint: CrossTrackConstraint,
    },
    DeleteConstraint {
        constraint_id: ConstraintId,
    },
    SetAutomationLane {
        lane: crate::automation::AutomationLane,
    },
    SetFrozenOutputs { track_id: TrackId, outputs: Vec<crate::freeze::FrozenOutput> },
    /// Updates an external VST3 plugin instance's state blob reference and reported latency.
    UpdateVst3StateBlob {
        instance_id: PluginInstanceId,
        state_blob: String,
        reported_latency_samples: u32,
    },
    /// Atomic multi-command batch executed as a single undoable step.
    Batch {
        commands: Vec<Command>,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectEditsArgs {
    /// Stable key for this logical edit. Reuse with identical steps after a lost response.
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub preview:bool,
    /// Short user-facing summary of this batch.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub summary: String,
    #[serde(default)]
    pub steps: Vec<crate::edits::EditStep>,
    #[serde(default)]
    pub groups: Vec<crate::edits::EditGroup>,
    /// The project beat range the user should hear before and after the edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audition_range: Option<BeatRange>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectEditGroup {
    pub summary: String,
    pub commands: Vec<Command>,
}

/// Parallel-universe branch management commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BranchCommand {
    Create {
        name: String,
        from: Option<crate::history::BranchOrigin>,
        switch_to: bool,
    },
    Switch {
        name: String,
    },
    Merge {
        source_branch: String,
    },
    Replace {
        source_branch: String,
    },
    Delete {
        name: String,
    },
}

/// Real-time transport commands sent over SPSC ring buffer to the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransportCommand {
    Play,
    Pause,
    Stop,
    Seek { beat: f64 },
    SetLoop { enabled: bool, range: Option<BeatRange> },
    /// Optional track clears all temporary monitor gates when absent. Solo and mute are exclusive.
    SetMonitor { session_id: uuid::Uuid, track_id: Option<TrackId>, mute: bool, solo: bool },
    SetMetronome { enabled: bool },
    TestTone { duration_ms: u32 },
    Panic,
    AuditionNote {
        track_id: TrackId,
        pitch: u8,
        velocity: f32,
        duration_ms: u32,
    },
}

/// Structured diff summary emitted on every committed mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StateDiffEvent {
    pub kind: String,
    pub summary: String,
    #[serde(default)]
    pub affected_track_id: Option<TrackId>,
    #[serde(default)]
    pub affected_clip_id: Option<ClipId>,
}
