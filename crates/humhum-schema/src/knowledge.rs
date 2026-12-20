//! Data-only music knowledge. A retrieval result never authorizes playback or edits.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchKnowledgeArgs {
    /// Chinese or English music question, or an exact i_… ID from search_instruments to inspect one sound.
    pub query: String,
    /// Filter by guide, instrument, snapshot, preset or plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Filter by musical role, e.g. bass, melody, harmony, rhythm, texture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Maximum results, default 5.
    #[schemars(range(min = 1, max = 20))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct KnowledgeText {
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KnowledgeHit {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub library: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_hint: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KnowledgeResults {
    pub hits: Vec<KnowledgeHit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KnowledgePack {
    pub id: String,
    pub version: String,
    pub entries: usize,
    pub model: String,
    pub revision: String,
    pub dimensions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KnowledgeStatus {
    pub packs: Vec<KnowledgePack>,
    pub edited: usize,
    pub bound: usize,
    pub sounds: usize,
    pub vectors: usize,
    pub model_installed: bool,
    pub manual_bindings: usize,
    pub db_bytes: u64,
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FieldConflict {
    pub id: Uuid,
    pub title: String,
    pub field: String,
    pub base: serde_json::Value,
    pub local: serde_json::Value,
    pub incoming: serde_json::Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Local,
    Incoming,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KnowledgePreview {
    pub pack: KnowledgePack,
    pub ticket: String,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub retained: usize,
    pub matched: usize,
    pub conflicts: Vec<FieldConflict>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KnowledgeDetail {
    pub hit: KnowledgeHit,
    pub retired: bool,
    pub original: KnowledgeText,
    pub current: KnowledgeText,
    pub pack: String,
    pub version: String,
    pub observed_version: Option<String>,
    pub library_version: Option<String>,
    pub vendor_id: Option<String>,
    pub parent: Option<Uuid>,
    pub sounds: Vec<String>,
    pub manual: Vec<String>,
    pub revision: String,
}

/// Desktop management only. Never offer import, writes or path access as model tools.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum KnowledgeAction {
    Status,
    Preview {
        path: String,
    },
    Import {
        path: String,
        ticket: String,
        #[serde(default)]
        resolution: Option<Resolution>,
        #[serde(default)]
        choices: BTreeMap<String, Resolution>,
    },
    InstallModel {
        directory: String,
    },
    RemoveModel,
    RemovePack {
        pack: String,
        version: String,
    },
    Browse {
        args: SearchKnowledgeArgs,
        #[serde(default)]
        edited_only: bool,
        #[serde(default)]
        unbound_only: bool,
        #[serde(default)]
        offset: usize,
    },
    Detail {
        id: Uuid,
    },
    Edit {
        id: Uuid,
        revision: String,
        text: KnowledgeText,
    },
    Bind {
        sound: String,
        id: Option<Uuid>,
    },
    ExportEdits {
        path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum KnowledgeResponse {
    Status(KnowledgeStatus),
    Preview(KnowledgePreview),
    Detail(Box<KnowledgeDetail>),
    Results(KnowledgeResults),
}
