use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3PluginDescriptor {
    pub plugin_id: String,
    pub plugin_uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<String>,
    pub name: String,
    pub vendor: String,
    pub category: String,
    pub version: String,
    pub path: String,
    pub is_instrument: bool,
    pub num_inputs: u32,
    pub num_outputs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vst3ScanStatus {
    Enumerating,
    Scanning,
    Cancelling,
    Complete,
    Cancelled,
    Failed,
}

impl Vst3ScanStatus {
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Complete | Self::Cancelled | Self::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ScanItem {
    pub path: String,
    pub plugins: Vec<Vst3PluginDescriptor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SoundScanStatus {
    Queued,
    Running,
    Complete,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SoundScanTask {
    pub installation_id: String,
    pub status: SoundScanStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ScanProgress {
    pub id: String,
    pub status: Vst3ScanStatus,
    pub total: usize,
    pub items: Vec<Vst3ScanItem>,
    pub refresh_only: bool,
    pub threads: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sound_tasks: Vec<SoundScanTask>,
    #[serde(default)]
    pub indexed: usize,
    #[serde(default)]
    pub index_total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ParamInfo {
    pub index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_id: Option<u32>,
    /// Number of transitions between discrete values, or zero for a continuous value.
    #[serde(default)]
    pub step_count: u32,
    pub name: String,
    pub label: String,
    pub value: f32,
    pub default_value: f32,
    pub is_automatable: bool,
    pub text: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ListVst3ParametersArgs {
    pub instance_id: String,
    /// When true, include only automatable parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatable_only: Option<bool>,
    /// Case-insensitive substring of the parameter name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_query: Option<String>,
    /// Read exactly one parameter by its index, including its current value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_index: Option<u32>,
    /// Native parameter ID from the same instance, suitable for automation targets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_id: Option<u32>,
    /// Index in the filtered result to start the page at. Defaults to zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Maximum number of items in the page, from 1 to 512.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SetVst3ParameterArgs {
    pub instance_id: String,
    /// Native parameter ID on this instance, also usable for automation.
    pub param_id: u32,
    /// Finite normalized value in 0..=1. Discrete controls follow the plugin step count.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub normalized_value: f32,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vst3ParameterChange {
    pub param_id: u32,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub normalized_value: f32,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVst3ParametersArgs {
    pub instance_id: String,
    #[schemars(length(min = 1))]
    pub parameters: Vec<Vst3ParameterChange>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ParametersReceipt {
    pub committed_version: Option<crate::ProjectVersion>,
    pub observed_parameters: Vec<Vst3ParamInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ParameterWriteReceipt {
    pub committed_version: Option<crate::ProjectVersion>,
    pub ok: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_parameter: Option<Vst3ParamInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScanVst3PluginsArgs {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginType {
    Instrument,
    Effect,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListVst3PluginsArgs {
    pub query: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<PluginType>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct CatalogSummary {
    pub instruments: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<usize>,
    pub presets: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CatalogPlugin {
    pub catalog_id: String,
    pub can_refresh_sounds: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_error: Option<String>,
    #[serde(flatten)]
    pub descriptor: Vst3PluginDescriptor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<CatalogSummary>,
}

impl Vst3PluginDescriptor {
    #[must_use]
    pub fn catalog_id(&self) -> String {
        match self.installation_id.as_deref() {
            Some(id) => format!("p_{}", id.get(..20).unwrap_or(id)),
            None => self.plugin_id.clone(),
        }
    }
}
