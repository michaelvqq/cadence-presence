use crate::model::{Player, Snapshot};

#[cfg(target_os = "macos")]
pub mod macos;

pub trait MediaSource {
    fn poll(&mut self) -> Vec<Result<Snapshot, MediaError>>;
}

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("Automation permission denied for {0:?}")]
    PermissionDenied(Player),
    #[error("media query timed out for {0:?}")]
    Timeout(Player),
    #[error("media query failed for {0:?}: {1}")]
    QueryFailed(Player, String),
    #[error("invalid media output for {0:?}: {1}")]
    InvalidOutput(Player, String),
}
