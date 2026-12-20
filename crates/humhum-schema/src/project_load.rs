use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectLoadProgress {
    pub elapsed_ms: u64,
    pub stage: ProjectLoadStage,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProjectLoadStage {
    ReadingProject,
    RestoringHistory { completed: usize, total: usize },
    WaitingForEngine,
    PreparingPlugins { completed: usize, total: usize },
    CompilingPlayback,
    PreparingMedia,
    ActivatingProject,
}
