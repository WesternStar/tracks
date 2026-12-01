//! Small file helpers.

use std::io::Write;
use std::path::Path;

use crate::{Result, SyncError};

/// Replace `path` with `bytes` so that a crash leaves either the old file or
/// the new one, never a mix.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.display().to_string();
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp).map_err(SyncError::io(format!("writing {name}")))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(SyncError::io(format!("writing {name}")))?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(SyncError::io(format!("replacing {name}")))
}

/// The file's contents, or `None` if there is no such file.
pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(SyncError::io(format!("reading {}", path.display()))(e)),
    }
}
