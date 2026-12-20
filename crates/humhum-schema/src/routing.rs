use crate::{PluginInstanceId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MAX_PLUGIN_BUSES: usize = 8;
pub const MAX_OUTPUT_PAIRS: u16 = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3Bus {
    /// Native bus index within its direction; zero is the main bus.
    pub index: u16,
    pub name: String,
    pub channels: u16,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3Buses {
    pub inputs: Vec<Vst3Bus>,
    pub outputs: Vec<Vst3Bus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AudioRoute {
    PluginOutput {
        instance_id: PluginInstanceId,
        bus_index: u16,
        target_bus: TrackId,
    },
    Sidechain {
        source_track: TrackId,
        instance_id: PluginInstanceId,
        bus_index: u16,
        #[serde(default)]
        pre_fader: bool,
        #[serde(default)]
        gain_db: f32,
    },
    /// Physical stereo output pair; pair 1 carries the master, pair 2 is channels 3–4.
    Cue {
        source_track: TrackId,
        output_pair: u16,
        #[serde(default)]
        pre_fader: bool,
        #[serde(default)]
        gain_db: f32,
    },
}

impl AudioRoute {
    pub fn instance_id(&self) -> Option<PluginInstanceId> {
        match *self {
            Self::PluginOutput { instance_id, .. } | Self::Sidechain { instance_id, .. } => {
                Some(instance_id)
            }
            Self::Cue { .. } => None,
        }
    }
    pub fn key(&self) -> String {
        match self {
            Self::PluginOutput {
                instance_id,
                bus_index,
                ..
            } => format!("output/{instance_id}/{bus_index}"),
            Self::Sidechain {
                source_track,
                instance_id,
                bus_index,
                ..
            } => format!("sidechain/{instance_id}/{bus_index}/{source_track}"),
            Self::Cue {
                source_track,
                output_pair,
                ..
            } => format!("cue/{output_pair}/{source_track}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditAudioRoute {
    pub route: AudioRoute,
    pub enabled: bool,
}
