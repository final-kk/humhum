use crate::{PluginInstanceId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutomationTarget {
    Volume,
    Pan,
    LowPass,
    ReverbSend { bus_id: TrackId },
    Vst3Parameter { instance_id: PluginInstanceId, param_id: u32 },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationInterpolation {
    #[default]
    Linear,
    Hold,
}

impl AutomationInterpolation {
    pub fn is_linear(&self) -> bool { *self == Self::Linear }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationPoint {
    pub beat: f64,
    pub value: f32,
    /// Interpolation from this point to the next one.
    #[serde(default, skip_serializing_if = "AutomationInterpolation::is_linear")]
    pub interpolation: AutomationInterpolation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationLane {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<TrackId>,
    pub target: AutomationTarget,
    pub points: Vec<AutomationPoint>,
}

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize,JsonSchema)]
#[serde(rename_all="snake_case")]
pub enum AutomationMode { Read, Touch, Latch, Write }

#[derive(Debug,Clone,Serialize,Deserialize,JsonSchema)]
#[serde(tag="action",rename_all="snake_case",deny_unknown_fields)]
pub enum AutomationGesture {
    Status,
    Arm { mode:AutomationMode, #[serde(default)] track_id:Option<TrackId>, target:AutomationTarget,
        /// Current control value, used when no curve exists.
        initial_value:f32 },
    Touch { pass_id:uuid::Uuid, value:f32 },
    Move { pass_id:uuid::Uuid, value:f32 },
    Release { pass_id:uuid::Uuid },
    Finish { pass_id:uuid::Uuid },
    Cancel { pass_id:uuid::Uuid },
}

#[derive(Debug,Clone,Copy)]
pub struct LiveAutomationValue { pub track_id:Option<TrackId>, pub target:AutomationTarget, pub value:f32 }
