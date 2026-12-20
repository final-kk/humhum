pub use humhum_schema::{Vst3ParamInfo, Vst3PluginDescriptor};
use serde::{Deserialize, Serialize};

pub const CONTROL_PROTOCOL_VERSION: u32 = 9;

#[derive(Serialize)]
pub(crate) struct ControlRequest<'a> {
    pub request_id: u64,
    #[serde(flatten)]
    pub request: &'a WorkerRequest,
}

#[derive(Deserialize)]
pub(crate) struct ControlReply {
    pub request_id: u64,
    #[serde(flatten)]
    pub response: WorkerResponse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitialPluginState {
    pub state_file_path: String,
    pub strict: bool,
    pub vst3_preset: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoadedPluginInfo {
    pub buses: humhum_schema::routing::Vst3Buses,
    pub slot_idx: u32,
    pub class_id: String,
    pub version: String,
    #[serde(default)]
    pub scoped_file_reads: u32,
    pub latency_samples: u32,
    pub num_inputs: u32,
    pub num_outputs: u32,
    pub accepts_midi: bool,
    pub produces_midi: bool,
    #[serde(default)]
    pub worker_load_ms: u64,
    #[serde(default)]
    pub worker_set_state_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateChunkInfo {
    /// Restoring a preset may change the negotiated bus layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<humhum_schema::routing::Vst3Buses>,
    pub slot_idx: u32,
    #[serde(default)]
    pub byte_len: u64,
    pub latency_samples: u32,
    #[serde(default)]
    pub worker_set_state_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vst3Program {
    pub param_id: u32,
    pub list_id: i32,
    pub index: u32,
    pub name: String,
    pub list_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StandardInstrumentSelection {
    Program {
        param_id: u32,
        list_id: i32,
        index: u32,
        name: String,
    },
    Preset {
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkerRequest {
    Handshake {
        control_protocol_version: u32,
        shm_name: String,
        req_event_name: String,
        resp_event_name: String,
        sample_rate: u32,
        max_block_size: u32,
        max_slots: u32,
    },
    ScanPlugins {
        search_paths: Vec<String>,
    },
    LoadPlugin {
        slot_idx: u32,
        plugin_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin_uid: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_version: Option<String>,
        is_offline: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_state: Option<InitialPluginState>,
    },
    UnloadPlugin {
        slot_idx: u32,
    },
    GetStateChunk {
        slot_idx: u32,
        output_file_path: String,
        vst3_preset: bool,
    },
    SetStateChunk {
        slot_idx: u32,
        state_file_path: String,
        strict: bool,
        vst3_preset: bool,
    },
    ListPrograms {
        slot_idx: u32,
    },
    PrepareInstrument {
        slot_idx: u32,
        selection: StandardInstrumentSelection,
        output_file_path: String,
    },
    DeliverEditorFile {
        slot_idx: u32,
    },
    ListParameters {
        slot_idx: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        param_index: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        param_id: Option<u32>,
        offset: usize,
    },
    SetParameter {
        slot_idx: u32,
        param_index: u32,
        normalized_value: f32,
    },
    OpenEditor {
        slot_idx: u32,
        title: String,
    },
    CloseEditor {
        slot_idx: u32,
    },
    ResetPlugin {
        slot_idx: u32,
    },
    Ping,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerResponse {
    Ok,
    HandshakeAck {
        #[serde(default)]
        control_protocol_version: u32,
        worker_pid: u32,
    },
    ScannedPlugins {
        plugins: Vec<Vst3PluginDescriptor>,
    },
    ModuleInitialized,
    LoadedPlugin(LoadedPluginInfo),
    StateChunk(StateChunkInfo),
    Programs {
        programs: Vec<Vst3Program>,
    },
    Parameters {
        params: Vec<Vst3ParamInfo>,
        total: usize,
    },
    Error {
        message: String,
    },
}
