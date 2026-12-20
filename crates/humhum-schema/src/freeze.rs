use crate::{Clip, DspKind, PluginInstanceId, ProjectState, SoundSource, Track, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrozenOutput {
    pub track_id: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<PluginInstanceId>,
    /// Zero is the main signal after inserts and before the track fader.
    pub bus_index: u16,
    pub sample_rate: u32,
    pub frames: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    pub clip: Clip,
}

impl FrozenOutput {
    pub fn playback_id(&self) -> TrackId {
        TrackId::from_uuid(self.clip.id.as_uuid())
    }
    pub fn port(&self) -> FreezePort {
        FreezePort {
            bus_index: self.bus_index,
            instance_id: if self.bus_index == 0 {
                None
            } else {
                self.instance_id
            },
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct FreezePort {
    pub bus_index: u16,
    /// Supply the owning instrument or insert UUID for an auxiliary output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<PluginInstanceId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum FreezeOperation {
    /// Omit outputs to capture all routed outputs and the main output together.
    Freeze {
        track_id: TrackId,
        #[serde(default)]
        outputs: Option<Vec<FreezePort>>,
    },
    Thaw {
        track_id: TrackId,
        #[serde(default)]
        outputs: Option<Vec<FreezePort>>,
    },
    Status {
        track_id: TrackId,
    },
}

impl ProjectState {
    pub fn frozen_output(&self, track: TrackId, index: u16) -> Option<&FrozenOutput> {
        self.frozen_outputs
            .iter()
            .find(|port| port.track_id == track && port.bus_index == index)
    }

    pub fn routed_freeze_ports(&self, track: &Track) -> Vec<FreezePort> {
        let mut indices = vec![FreezePort {
            bus_index: 0,
            instance_id: None,
        }];
        indices.extend(self.audio_routes.iter().filter_map(|r| match *r {
            crate::routing::AudioRoute::PluginOutput { instance_id,bus_index,.. } if
                matches!(&track.source, SoundSource::ExternalVst3(cfg) if cfg.instance_id==instance_id)
                || track.dsp_chain.iter().any(|s|matches!(&s.kind,DspKind::ExternalVst3(cfg) if cfg.instance_id==instance_id)) =>
                    Some(FreezePort {bus_index,instance_id:Some(instance_id)}),
            _ => None,
        }));
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    pub fn fully_frozen(&self, track: &Track) -> bool {
        self.frozen_output(track.id, 0).is_some()
            && self.routed_freeze_ports(track).iter().all(|key| {
                self.frozen_outputs
                    .iter()
                    .any(|port| port.track_id == track.id && port.port() == *key)
            })
    }
}
