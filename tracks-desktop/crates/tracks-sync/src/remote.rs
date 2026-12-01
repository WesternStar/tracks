//! Where devices leave their documents for each other.

use std::path::PathBuf;

use crate::{Result, SyncError};

/// A file in a remote, and a token that changes whenever its content does
/// (a checksum or version number).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub name: String,
    pub version: String,
}

/// A flat store of named files that every device can read and write.
///
/// Each device only ever writes its own file, so a remote needs no locking.
pub trait Remote {
    /// Every Tracks document file there is.
    fn list(&mut self) -> Result<Vec<RemoteFile>>;
    fn download(&mut self, name: &str) -> Result<Vec<u8>>;
    /// Create or replace a file.
    fn upload(&mut self, name: &str, bytes: &[u8]) -> Result<()>;
}

/// Document files are named after the device that writes them.
pub fn document_name(device: &str) -> String {
    format!("tracks-{device}.automerge")
}

pub(crate) fn is_document_name(name: &str) -> bool {
    name.starts_with("tracks-") && name.ends_with(".automerge")
}

/// A folder on disk: for tests, and for anyone who would rather sync with
/// Syncthing or a mounted network drive than Google Drive.
pub struct DirRemote {
    dir: PathBuf,
}

impl DirRemote {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

impl Remote for DirRemote {
    fn list(&mut self) -> Result<Vec<RemoteFile>> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(SyncError::io(format!("reading {}", self.dir.display()))(e)),
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.map_err(SyncError::io("reading the sync folder"))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_document_name(&name) {
                continue;
            }
            // Size and modification time stand in for a checksum.
            let meta = entry.metadata().map_err(SyncError::io(&name))?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or_default();
            files.push(RemoteFile {
                name,
                version: format!("{}-{modified}", meta.len()),
            });
        }
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(files)
    }

    fn download(&mut self, name: &str) -> Result<Vec<u8>> {
        std::fs::read(self.dir.join(name)).map_err(SyncError::io(format!("reading {name}")))
    }

    fn upload(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)
            .map_err(SyncError::io(format!("creating {}", self.dir.display())))?;
        crate::files::write_atomic(&self.dir.join(name), bytes)
    }
}
