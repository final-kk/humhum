use crate::TrackId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A runtime problem associated with a track, or with the master channel when the ID is absent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
pub struct TrackIssue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<TrackId>,
    pub code: String,
    pub label: String,
    pub message: String,
}
