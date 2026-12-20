use crate::composition::{CompositionModel, IntentStrategy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartComposition {
    pub model: CompositionModel,
    #[serde(default)]
    pub intent: IntentStrategy,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectApi {
    pub query: String,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScriptMode {
    Check,
    Preview,
    #[default]
    Run,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecuteScript {
    pub code: String,
    #[serde(default)]
    pub mode: ScriptMode,
    /// Integer seed for reproducible randomness. Defaults to zero.
    #[serde(default)]
    pub seed: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Deduplicates identical draft submissions at the project edit boundary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
}
