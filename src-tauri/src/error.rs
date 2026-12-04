// Unified error type for Tauri commands. Serializes to a plain string so the
// frontend receives a readable message (mirrors the Electron handlers' thrown Errors).
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum InstallerError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("download failed: {0}")]
    Download(String),
    #[error("pty error: {0}")]
    Pty(String),
    #[error("{0}")]
    Other(String),
    /// Windows: CLI `version` is installed and checked beside the one in use, which couldn't be
    /// replaced yet. A later install of that version only switches; the update schedule tries
    /// again at its next tick (`Updates::switch_waits`).
    #[cfg_attr(not(windows), allow(dead_code))]
    #[error("{message}")]
    SwitchPending { version: String, message: String },
}

impl Serialize for InstallerError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

pub type CmdResult<T> = std::result::Result<T, InstallerError>;

/// A refusal from the caller check (`plugins::caller::require_main_frame`) reaches the window as
/// its sentence.
impl From<crate::workspace::models::WorkspaceError> for InstallerError {
    fn from(e: crate::workspace::models::WorkspaceError) -> Self {
        InstallerError::Other(e.message)
    }
}
