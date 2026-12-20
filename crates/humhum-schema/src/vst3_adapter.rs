use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const ADAPTER_MANIFEST_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeInstrumentArgs {
    pub track_id: crate::TrackId,
    /// MIDI keys, 0..127. At most 512 key/velocity pairs in one isolated pass.
    pub pitches: Vec<u8>,
    /// MIDI velocities 1..127. Defaults to [96].
    pub velocities: Option<Vec<u8>>,
    /// MIDI channel 1..16, defaults to 1.
    pub channel: Option<u8>,
    /// Controller number and value pairs sent before the first note.
    #[serde(default)]
    pub controls: Vec<[u8; 2]>,
    /// Held note time in ms, 30..2000. Default 350.
    pub duration_ms: Option<u32>,
    /// Release time in ms, 50..2000. Default 250.
    pub gap_ms: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PitchResponse {
    pub pitch: u8,
    pub velocity: u8,
    pub peak_dbfs: f32,
    pub baseline_dbfs: f32,
    pub rise_db: f32,
    pub attempts: u8,
    pub isolated_retry: bool,
    pub onset_ms: Option<f32>,
    pub tail_dbfs: f32,
    pub status: ProbeStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus { Signal, Quiet, Inconclusive }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProbeInstrumentReply {
    pub version: crate::ProjectVersion,
    pub track_id: crate::TrackId,
    pub channel: u8,
    pub duration_ms: u32,
    pub gap_ms: u32,
    pub load_ms: u64,
    pub scan_ms: u64,
    pub cached: bool,
    pub controls: Vec<[u8;2]>,
    pub sound_key: String,
    pub instrument_id: Option<String>,
    pub responses: Vec<PitchResponse>,
}
pub const ADAPTER_PROTOCOL_VERSION: u32 = 1;
/// A neutral binding for a loaded preset without a verified MIDI profile.
pub const UNMAPPED_VST3_PROFILE_ID: &str = "vst3_unmapped";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Vst3AdapterFormat {
    Vst3,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3PluginKey {
    pub format: Vst3AdapterFormat,
    pub class_id: String,
}

impl Vst3PluginKey {
    #[must_use]
    pub fn has_canonical_class_id(&self) -> bool {
        self.class_id.len() == 32
            && self
                .class_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'A'..=b'F'))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3AdapterManifest {
    pub manifest_version: u32,
    pub id: String,
    #[serde(rename = "match")]
    pub plugin_match: Vst3AdapterMatch,
    pub runtime: Vst3AdapterRuntime,
    pub capabilities: Vst3AdapterCapabilities,
    /// Other components served by this package's runtime.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Vst3AdapterComponent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3AdapterComponent {
    pub id: String,
    #[serde(rename = "match")]
    pub plugin_match: Vst3AdapterMatch,
    pub capabilities: Vst3AdapterCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3AdapterMatch {
    pub format: Vst3AdapterFormat,
    pub class_id: String,
    /// Declared compatibility baseline. Does not restrict plugin discovery or use.
    pub version: String,
    /// Names of consecutive parameters starting at index zero while the
    /// component is initializing. A changed name signals readiness.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub initializing_parameter_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vst3AdapterRuntimeKind {
    Process,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3AdapterRuntime {
    pub kind: Vst3AdapterRuntimeKind,
    pub entrypoint: String,
    pub protocol_version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3AdapterCapabilities {
    pub provides: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterDiagnostic {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vst3AdapterTargetKind {
    Installation,
    Track,
    Instance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Vst3AdapterTarget {
    Installation {
        /// Short ID from list_vst3_plugins.
        plugin_id: String,
    },
    Track {
        track_id: crate::TrackId,
        /// Short ID from list_vst3_plugins.
        plugin_id: String,
    },
    Instance {
        instance_id: crate::PluginInstanceId,
    },
}

impl Vst3AdapterTarget {
    #[must_use]
    pub fn kind(&self) -> Vst3AdapterTargetKind {
        match self {
            Self::Installation { .. } => Vst3AdapterTargetKind::Installation,
            Self::Track { .. } => Vst3AdapterTargetKind::Track,
            Self::Instance { .. } => Vst3AdapterTargetKind::Instance,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vst3AdapterEffect {
    Read,
    FileTask,
    ProjectState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterCapability {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_terms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<Vst3AdapterCapabilityRelation>,
    pub targets: Vec<Vst3AdapterTargetKind>,
    pub effect: Vst3AdapterEffect,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterCapabilityRelation {
    pub capability_id: String,
    pub targets: Vec<Vst3AdapterTargetKind>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterCapabilityExample {
    pub arguments: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterCapabilityDescription {
    pub capability: Vst3AdapterCapability,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<Vst3AdapterCapabilityExample>,
    pub input_schema: serde_json::Value,
    pub output_schema: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListVst3AdapterCapabilitiesArgs {
    #[serde(default)]
    pub include_schema: bool,
    pub target: Vst3AdapterTarget,
    /// Filter by the capability's single primary category.
    pub category: Option<String>,
    /// Search capability titles, summaries, aliases and IDs.
    pub query: Option<String>,
    /// List capabilities linked from this capability ID that apply to the target.
    pub related_to: Option<String>,
    /// Maximum number of entries in one page. Defaults to 20.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u16>,
    /// Continue with next_cursor from an earlier page of the same query.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DescribeVst3AdapterCapabilityArgs {
    pub target: Vst3AdapterTarget,
    pub capability_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CallVst3AdapterCapabilityArgs {
    pub target: Vst3AdapterTarget,
    pub capability_id: String,
    /// Provide a JSON object matching the capability's input schema.
    #[schemars(with = "std::collections::BTreeMap<String, serde_json::Value>")]
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum InstrumentProbe {
    Measured {
        pitches: [u8; 3],
        attempts: u8,
        velocity: u8,
        peak_dbfs: f32,
        onset_ms: f32,
    },
    NoSignal {
        pitches: [u8; 3],
        attempts: u8,
        velocity: u8,
        window_ms: u32,
    },
    Inconclusive {
        pitches: [u8; 3],
        attempts: u8,
        velocity: u8,
        baseline_dbfs: f32,
    },
    Unavailable {
        error: String,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterCallReply {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe: Option<InstrumentProbe>,
    pub result: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_version: Option<crate::ProjectVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<crate::PluginInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3AdapterCapabilityList {
    pub capabilities: Vec<Vst3AdapterCapability>,
    pub diagnostics: Vec<Vst3AdapterDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchInstrumentsArgs {
    /// Optional plugin name or short ID from list_vst3_plugins. For effect presets, specify the exact effect name or ID.
    pub plugin: Option<String>,
    /// A musical role, instrument name, preset name or library, such as 大提琴 or jazz drums.
    pub query: Option<String>,
    /// Primary instrument category, such as strings, drums, bass or keys.
    pub category: Option<String>,
    /// Maximum results per page. Defaults to 10.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u16>,
    /// Continue the same search with the previous response's next_cursor.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoadInstrumentArgs {
    pub track_id: crate::TrackId,
    /// Short ID returned by search_instruments.
    pub instrument_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoadInstrumentsArgs {
    #[schemars(length(min = 1))]
    pub assignments: Vec<LoadInstrumentArgs>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum InstrumentRequest {
    Single(LoadInstrumentArgs),
    Group(LoadInstrumentsArgs),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InstrumentSearchHit {
    pub id: String,
    pub plugin: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InstrumentSearchReply {
    pub total: usize,
    pub instruments: Vec<InstrumentSearchHit>,
    pub diagnostics: Vec<Vst3AdapterDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InstrumentLoadReply {
    pub timing:InstrumentLoadTimings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe: Option<InstrumentProbe>,
    pub track_id: crate::TrackId,
    pub instrument_id: String,
    pub plugin_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    pub instance_id: crate::PluginInstanceId,
    pub revision: u64,
    pub committed_version: crate::ProjectVersion,
    /// A profile ID reused for a verified sound source, or null when the mapping is unknown.
    pub profile_id: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstrumentLoadTimings {
    pub queue_ms: u64,
    pub preparation_ms: u64,
    pub staging_ms: u64,
    pub probe_ms: u64,
    pub publish_ms: u64,
    pub total_ms: u64,
    pub concurrency: usize,
    pub available_mib: Option<u64>,
}
