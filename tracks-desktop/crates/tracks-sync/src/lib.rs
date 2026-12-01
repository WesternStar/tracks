//! Sync between devices. See SYNC_PLAN.md at the repository root.
//!
//! Each device keeps an Automerge document beside its database. A sync merges
//! the other devices' documents into it, records local edits in it, repairs
//! what merging can break, and makes the database match. Devices exchange
//! documents through a [`Remote`]: Google Drive, or a plain folder.

mod doc;
mod engine;
mod error;
mod files;
#[cfg(feature = "drive")]
pub mod google;
mod remote;
mod repair;

pub use engine::{Report, Syncer};
pub use error::SyncError;
pub use remote::{DirRemote, Remote, RemoteFile, document_name};

pub type Result<T> = std::result::Result<T, SyncError>;

/// The sync folder for the database at `db_path`: `sync/` beside it, like
/// `backups/`.
pub fn folder_beside(db_path: &std::path::Path) -> std::path::PathBuf {
    db_path
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("sync")
}
