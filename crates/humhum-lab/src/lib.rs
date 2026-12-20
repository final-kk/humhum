//! Lab coordinates independent worktrees. No dependency from playback to this crate.
pub mod comparison;
pub mod scenarios;
pub mod workspace;
pub mod worktree;
use std::time::{SystemTime, UNIX_EPOCH};
pub type Result<T> = std::result::Result<T, String>;
pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
