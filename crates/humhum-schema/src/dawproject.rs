use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum DawProjectOperation {
    Preflight {
        #[serde(default,skip_serializing_if="crate::media::MediaScope::is_project")]
        scope:crate::media::MediaScope,
        source_path: String,
    },
    ConfirmImport {
        preparation_id: Uuid,
        destination_path: String,
    },
    DiscardImport {
        preparation_id: Uuid,
    },
    VerifyExport,
    Export {
        /// Single output filename in a new project export batch.
        destination_path: String,
    },
    ReconnectVst3 {
        instance_id: crate::PluginInstanceId,
        installation_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DawProjectIssue {
    pub object: String,
    pub feature: String,
    pub detail: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DawProjectReport {
    pub name: String,
    pub tracks: usize,
    pub clips: usize,
    pub automation_lanes: usize,
    pub vst3_devices: usize,
    pub issues: Vec<DawProjectIssue>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DawProjectReceipt {
    pub preparation_id: Option<Uuid>,
    pub destination_path: Option<String>,
    pub report: DawProjectReport,
}
