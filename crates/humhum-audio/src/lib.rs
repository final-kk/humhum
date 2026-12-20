#[cfg(test)]
mod rt_test_alloc;
pub mod assets;
mod jam;
pub mod device;
pub mod error;
pub mod export;
pub mod offline;
mod monitor;
pub use monitor::{MonitorHandle, MonitorIngress, MonitorStats};
mod phrase;
mod scheduling;
pub mod realtime;
pub mod recording;
pub mod recording_monitor;
pub mod runtime;
pub mod vst3_bridge;
#[cfg(windows)]
mod wasapi_output;
#[cfg(windows)]
pub mod asio;

pub use assets::{AudioAssetCache, AudioAssetSnapshot, AudioClipBuffer};
pub use error::AudioError;
pub use offline::{BounceResult, OfflineBounceEngine};
pub use realtime::{AudioEngineSlot, MediaRebindReceipt, RealtimeAudioEngine};
pub use runtime::{AudioGraphExecutor, MAX_BLOCK_SIZE, TransportCursor};
mod vst3_ports;
mod vst3_realtime;
pub use vst3_realtime::{RealtimeVst3Dispatcher, RealtimeVst3Slot, RealtimeVst3Stats, VST3_REALTIME_FRAMES};
pub use vst3_bridge::Vst3AudioBridge;
