use crate::automation::AutomationLane;
use crate::ids::{ClipId, TrackId};
use crate::project::{Clip, DspSlot, GlobalContext, MasterBus, MixerChannel, ProjectState};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Live background VST3 plugin hydration progress broadcast to desktop clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginHydrationStatus {
    pub completed: usize,
    pub total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_plugin: Option<String>,
}

/// Incremental domain-scoped state patch sent to UI projections instead of full 27 MB snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StatePatch {
    FullSnapshot {
        state: Box<ProjectState>,
    },
    RuntimeStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin_hydration: Option<PluginHydrationStatus>,
    },
    TrackMixer {
        track_id: TrackId,
        mixer: MixerChannel,
    },
    TrackMeta {
        track_id: TrackId,
        name: String,
        color: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color_mode: Option<crate::TrackColorMode>,
    },
    TrackDsp {
        track_id: TrackId,
        dsp_chain: Vec<DspSlot>,
    },
    MasterBus {
        master: MasterBus,
    },
    ClipUpsert {
        track_id: TrackId,
        clip: Box<Clip>,
    },
    ClipRemove {
        track_id: TrackId,
        clip_id: ClipId,
    },
    ClipTransfer {
        from_track_id: TrackId,
        to_track_id: TrackId,
        clip: Box<Clip>,
    },
    Global {
        global: GlobalContext,
    },
    Automation {
        automation: Vec<AutomationLane>,
    },
}
