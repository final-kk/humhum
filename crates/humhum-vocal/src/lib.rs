mod model;
pub mod diffsinger;
pub mod humming;
pub mod score;
pub mod voice_catalog;

use humhum_schema::vocal::{VocalRenderResult, VocalSynthesisRequest};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use humhum_onnx::environment as inference_environment;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerRequest {
    pub bank: PathBuf,
    pub vocoder: PathBuf,
    pub output: PathBuf,
    pub request: VocalSynthesisRequest,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkerReply {
    pub render: Option<VocalRenderResult>,
    pub error: Option<String>,
}
