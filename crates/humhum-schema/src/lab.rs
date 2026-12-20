//! Research metadata has its own entry point. No credentials or active project state here.
use crate::{
    agent_config::{AgentExecution, ModelRef},
    composition::{CompositionModel, IntentStrategy},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub route: CompositionModel,
    pub model: Option<ModelRef>,
    pub execution: AgentExecution,
    pub intent: IntentStrategy,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Stage {
    Agent {
        prompt: String,
    },
    Script {
        source: String,
    },
    Manual {
        instruction: String,
    },
    Model {
        model: ModelRef,
    },
    Checkpoint {
        name: String,
    },
    Render,
    Verify {
        min_tracks: usize,
        min_notes: usize,
        #[serde(default)]
        preserve_expression: bool,
    },
    Review {
        instruction: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub project: Uuid,
    pub name: String,
    pub commit: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub id: Uuid,
    pub name: String,
    pub question: String,
    pub base: Source,
    pub origin: Source,
    pub scenario: Option<String>,
    pub folder: String,
    pub parent: Option<Uuid>,
    pub stages: Vec<Stage>,
    pub created: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Paused,
    Manual,
    Review,
    Stopped,
    Interrupted,
    Failed,
    Done,
}
impl Status {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Stopped | Self::Interrupted | Self::Failed | Self::Done
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub id: Uuid,
    pub project: Uuid,
    pub group: Uuid,
    pub folder: String,
    pub condition: Condition,
    pub repetition: u32,
    pub retry_of: Option<Uuid>,
    pub status: Status,
    pub stage: usize,
    pub created: u64,
    pub updated: u64,
    pub build: String,
    pub initial: String,
    pub head: String,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    pub workers: usize,
    pub instruments: usize,
    pub renders: usize,
    pub vocals: usize,
    pub models: usize,
}
impl Default for Resources {
    fn default() -> Self {
        Self {
            workers: 2,
            instruments: 2,
            renders: 2,
            vocals: 2,
            models: 2,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub format: String,
    pub id: Uuid,
    pub name: String,
    pub resources: Resources,
    pub studies: Vec<Study>,
    pub trials: Vec<Trial>,
    pub imports: Vec<Import>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub id: Uuid,
    pub project: Uuid,
    pub collection_folder: String,
    pub record: Uuid,
    pub head: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Design {
    pub name: String,
    pub question: String,
    pub parent: Option<Uuid>,
    pub stages: Vec<Stage>,
    pub conditions: Vec<Condition>,
    pub repeats: u32,
    pub start: Start,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Start {
    Empty,
    Template {
        scenario: String,
    },
    Project {
        path: String,
        commit: Option<String>,
    },
    Trial {
        id: Uuid,
    },
    Base {
        group: Uuid,
    },
}
