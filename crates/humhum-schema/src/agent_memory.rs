//! Creative preferences are inert text. They are never permissions or edit locks.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    User,
    Project,
    Branch,
    Section,
    Candidate,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Memo {
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<uuid::Uuid>,
    pub key: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub note: Memo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub source: String,
    pub updated_at: u64,
}
