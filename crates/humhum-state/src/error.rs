use humhum_schema::{
    ChordEventId, ClipId, ConstraintId, DspNodeId, PluginInstanceId, SectionId, TrackId,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StateError {
    #[error("validation failed: {0}")]
    Validation(String),

    #[error("track not found: {0}")]
    TrackNotFound(TrackId),

    #[error("clip {clip_id} not found on track {track_id}")]
    ClipNotFound { track_id: TrackId, clip_id: ClipId },

    #[error("DSP node {node_id} not found on track {track_id}")]
    DspNodeNotFound {
        track_id: TrackId,
        node_id: DspNodeId,
    },

    #[error("section not found: {0}")]
    SectionNotFound(SectionId),

    #[error("chord event not found: {0}")]
    ChordNotFound(ChordEventId),

    #[error("constraint not found: {0}")]
    ConstraintNotFound(ConstraintId),

    #[error("VST3 plugin instance not found: {0}")]
    PluginInstanceNotFound(PluginInstanceId),

    #[error("routing cycle detected involving track {0}")]
    RoutingCycle(TrackId),

    #[error("cannot remove track {0}: referenced by routing or sends")]
    TrackInUse(TrackId),

    #[error("branch already exists: {0}")]
    BranchAlreadyExists(String),

    #[error("branch not found: {0}")]
    BranchNotFound(String),

    #[error("cannot delete active or main branch: {0}")]
    CannotDeleteBranch(String),

    #[error("merge conflict between '{source_branch}' and '{target_branch}': {details}")]
    MergeConflict {
        source_branch: String,
        target_branch: String,
        details: String,
    },

    #[error("nothing to undo")]
    NothingToUndo,

    #[error("nothing to redo")]
    NothingToRedo,

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(String),
}
