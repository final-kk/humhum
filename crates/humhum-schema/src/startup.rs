use crate::project_load::ProjectLoadProgress;
use serde::{Deserialize, Serialize};

/// Startup messages travel over the owned desktop/daemon pipes before gRPC is available.
pub const PREFIX: &str = "humhum-startup ";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartupProgress {
    pub project: Option<String>,
    pub progress: ProjectLoadProgress,
}
