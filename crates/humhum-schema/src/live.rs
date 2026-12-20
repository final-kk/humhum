use crate::ids::{DspNodeId, TrackId};
use crate::project::{CompressorParams, EqParams, ReverbParams};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Real-time parameter override sent directly to the audio engine during interactive drags/nudges.
/// Strictly `Copy` and allocation-free so it can cross the SPSC ring buffer into the RT audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveParamCommand {
    SetTrackVolume {
        track_id: TrackId,
        volume_db: f32,
    },
    SetTrackPan {
        track_id: TrackId,
        pan: f32,
    },
    SetMasterVolume {
        volume_db: f32,
    },
    SetEq {
        node_id: DspNodeId,
        params: EqParams,
    },
    SetCompressor {
        node_id: DspNodeId,
        params: CompressorParams,
    },
    /// Lookahead delay is intentionally excluded so PDC remains invariant during live preview.
    SetLimiter {
        node_id: DspNodeId,
        ceiling_db: f32,
        release_ms: f32,
    },
    SetReverb {
        node_id: DspNodeId,
        params: ReverbParams,
    },
    ClearTrack {
        track_id: TrackId,
    },
    ClearMaster,
    ClearDsp {
        node_id: DspNodeId,
    },
    ClearAll,
}
