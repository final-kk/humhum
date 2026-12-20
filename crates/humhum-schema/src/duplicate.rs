use crate::TrackId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Each,
    Group,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Contents {
    pub clips: bool,
    pub source: bool,
    pub effects: bool,
    pub mixer: bool,
    pub routing: bool,
    pub automation: bool,
    pub input: bool,
    pub takes: bool,
}

impl Default for Contents {
    fn default() -> Self {
        Self {
            clips: true,
            source: true,
            effects: true,
            mixer: true,
            routing: true,
            automation: true,
            input: false,
            takes: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicatePreferences {
    pub contents: Contents,
    pub single: Placement,
    pub multiple: Placement,
    pub select_copies: bool,
    pub show_options: bool,
}

impl Default for DuplicatePreferences {
    fn default() -> Self {
        Self {
            contents: Contents::default(),
            single: Placement::Each,
            multiple: Placement::Group,
            select_copies: true,
            show_options: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CopyLabel {
    #[default]
    Copy,
    #[serde(rename = "zh")]
    Chinese,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateTracks {
    #[schemars(length(min = 1))]
    pub track_ids: Vec<TrackId>,
    pub placement: Placement,
    #[schemars(range(min = 1, max = 32))]
    pub copies: u8,
    #[serde(default)]
    pub contents: Contents,
    #[serde(default)]
    pub label: CopyLabel,
}

// Derive identities from the command so previews, receipts and replay agree.
pub fn copy_id(operation: TrackId, index: u8, original: TrackId) -> TrackId {
    let group = Uuid::new_v5(&operation.as_uuid(), &[index]);
    TrackId(Uuid::new_v5(&group, original.as_uuid().as_bytes()))
}
