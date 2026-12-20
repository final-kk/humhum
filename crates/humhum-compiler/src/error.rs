use humhum_schema::TrackId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CompileError {
    #[error("invalid tempo map: {0}")]
    InvalidTempoMap(String),

    #[error("routing cycle detected involving track {0}")]
    RoutingCycle(TrackId),

    #[error("invalid audio route: {0}")]
    AudioRoute(String),

    #[error("referenced bus track not found: {0}")]
    MissingBus(TrackId),
}
