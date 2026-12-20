pub mod child_process;
pub mod init_guard;
pub mod process;
pub mod protocol;
pub mod shm_layout;
#[cfg(windows)]
pub mod win32_shm;

pub use init_guard::{
    BoostIpcHealReport, LockCorruptionKind, PluginInitGate, QuarantinedLock,
    has_vst3_moduleinfo_json, heal_ni_boost_interprocess_locks, heal_ni_locks_for_batch,
    is_ni_product_scan_module,
};
pub use process::{
    IpcError, IpcRtError, LoadPluginSpec, PluginLoadTimings, Vst3WorkerProcess,
};
pub use protocol::{
    InitialPluginState, LoadedPluginInfo, StandardInstrumentSelection, StateChunkInfo,
    Vst3ParamInfo, Vst3PluginDescriptor, Vst3Program, WorkerRequest, WorkerResponse,
};
pub use shm_layout::{
    AUX_BUSES, BusInput, FLAG_FLUSH_TAIL, FLAG_OFFLINE, FLAG_PLAYING, MAX_VST3_SLOTS, SHM_MAGIC,
    SHM_MAX_BLOCK_SIZE, SHM_MAX_MIDI_EVENTS, SHM_MAX_PARAM_EVENTS, SHM_PROTOCOL_VERSION,
    SLOT_STATE_EMPTY, SLOT_STATE_FAULTED, SLOT_STATE_READY, SLOT_STATE_UNLOADING, ShmHeader,
    ShmMidiEvent, ShmParamEvent, ShmPluginSlot, ShmRegion, Vst3Block, shm_region_byte_size,
};
