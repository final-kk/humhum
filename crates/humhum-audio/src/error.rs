use thiserror::Error;
use humhum_schema::{PluginInstanceId, TrackId};
use humhum_worker_ipc::IpcRtError;

#[derive(Debug, Error)]
#[error("VST3 render failed at revision {revision}, {location}, instance {instance_id}, samples {start_sample}..{end_sample}: {cause}", location = track_id.map_or_else(|| "master bus".into(), |id| format!("track {id}")))]
pub struct Vst3RenderFault {
    pub revision: u64,
    pub track_id: Option<TrackId>,
    pub instance_id: PluginInstanceId,
    pub start_sample: u64,
    pub end_sample: u64,
    #[source]
    pub cause: IpcRtError,
}

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio graph requires {required} {resource}; supported maximum is {limit}")]
    Capacity { resource: &'static str, required: usize, limit: usize },

    #[error("invalid audio graph: {0}")]
    InvalidGraph(&'static str),

    #[error("audio device error: {0}")]
    Device(String),

    #[error("WAV I/O error: {0}")]
    Wav(#[from] hound::Error),

    #[error("audio asset error: {0}")]
    Asset(String),

    #[error("filesystem I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("empty render range")]
    EmptyRange,

    #[error(transparent)]
    Vst3Render(#[from] Vst3RenderFault),

    #[error("{0}")]
    InvalidPhrase(&'static str),
}
