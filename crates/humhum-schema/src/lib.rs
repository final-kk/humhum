pub mod agent;
pub mod approval;
pub mod precision;
pub mod numeric;
pub mod automation;
pub mod command;
pub mod composition;
pub mod creation;
pub mod dawproject;
pub mod device;
pub mod diagnostics;
pub mod duplicate;
pub mod edits;
pub mod freeze;
pub mod history;
pub mod ids;
pub mod knowledge;
pub mod live;
pub mod media;
pub use media::SaveProjectArgs;
pub mod patch;
pub mod profile;
pub mod project;
pub mod project_load;
pub mod query;
pub mod routing;
pub mod settings;
pub mod shortcuts;
pub mod agent_config;
pub mod agent_memory;
pub mod ui;
pub mod telemetry;
pub mod startup;
pub mod takes;
pub mod vocal;
pub mod vst3;
pub mod vst3_adapter;

pub use approval::ApprovalReview;
pub use command::{BranchCommand, Command, StateDiffEvent, TransportCommand};
pub use ids::{
    ChordEventId, ClipId, ConstraintId, DspNodeId, NoteId, PluginInstanceId, SectionId, TrackId,
};
pub use live::LiveParamCommand;
pub use patch::{PluginHydrationStatus, StatePatch};
pub use profile::{ArticulationRule, InstrumentProfile, KeyswitchTiming, NoteTransitionRule, default_profile};
pub use project::{
    Articulation, AudioClip, BeatRange, CURRENT_SCHEMA_VERSION, ChordEvent, ChordQuality, Clip,
    ClipContent, CompressorParams, CrossTrackConstraint, DspKind, DspSlot, EqBand, EqFilterType,
    EqParams, ExpressionKind, ExpressionLane, ExpressionPoint, GainParams, GlobalContext,
    KeySignature, LimiterParams, MasterBus, MixerChannel, NativeSynthConfig, NativeSynthPreset, NotePerformance,
    OutputTarget, ProjectState, ReverbParams, ScaleMode, SectionMarker, SemanticNote, SendRoute,
    SoundSource, SymbolicClip, TempoPoint, TimeSignaturePoint, Track, TrackColorMode, TrackKind,
    Vst3PluginConfig, is_valid_blob_hash,
};
pub use settings::{
    AppPreferences, ResourcePaths, AppSettings, AppSettingsSnapshot, ConfigMigrationReport, Vst3ModuleFingerprint, Vst3ScanCache,
};
pub use telemetry::{
    AudioTelemetry, MAX_TELEMETRY_TRACKS, MaskingHotspot, RealtimeMeterFrame, SPECTRUM_BAND_COUNT,
    STEREO_SCOPE_POINTS, SpectrumBand, TrackMeterSnapshot, TrackTelemetry, TransportSnapshot,
};
pub use vst3::{Vst3ParamInfo, Vst3PluginDescriptor};
pub use vst3_adapter::{
    ADAPTER_MANIFEST_VERSION, ADAPTER_PROTOCOL_VERSION, Vst3AdapterCapabilities,
    Vst3AdapterDiagnostic, Vst3AdapterFormat, Vst3AdapterManifest, Vst3AdapterMatch,
    Vst3AdapterRuntime, Vst3AdapterRuntimeKind, Vst3PluginKey,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ProjectVersion {
    pub session_id: String,
    pub branch: String,
    pub revision: u64,
    pub sequence: u64,
    #[serde(default)]
    pub head_commit: String,
}

pub mod lab;
pub mod scripting;
