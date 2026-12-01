//! Export, backup and restore to files, for the Data screen.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use jiff::Timestamp;
use tracks_store::{BackupInfo, Store, inspect_backup};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    TodosCsv,
    NotesCsv,
    Ical,
}

/// Where exports and backups go unless the user says otherwise: the documents
/// folder, or the home folder, or the working directory.
pub fn default_folder() -> PathBuf {
    directories::UserDirs::new()
        .map(|dirs| dirs.document_dir().unwrap_or(dirs.home_dir()).to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn stamp(now: Timestamp) -> String {
    now.strftime("%Y%m%dT%H%M%SZ").to_string()
}

fn folder(text: &str) -> Result<PathBuf> {
    let path = PathBuf::from(text.trim());
    if text.trim().is_empty() || !path.is_dir() {
        bail!("{:?} is not a folder", text.trim());
    }
    Ok(path)
}

/// Write an export into `folder` under a time-stamped name. Never overwrites.
pub fn export(store: &Store, what: Export, folder_text: &str, now: Timestamp) -> Result<PathBuf> {
    let name = match what {
        Export::TodosCsv => format!("tracks-todos-{}.csv", stamp(now)),
        Export::NotesCsv => format!("tracks-notes-{}.csv", stamp(now)),
        Export::Ical => format!("tracks-{}.ics", stamp(now)),
    };
    let path = folder(folder_text)?.join(name);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("could not create {}", path.display()))?;
    let written = match what {
        Export::TodosCsv => store.export_todos_csv(&file),
        Export::NotesCsv => store.export_notes_csv(&file),
        Export::Ical => store.export_ical(&file),
    };
    if let Err(error) = written {
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}

/// Write a backup into `folder` under a time-stamped name.
pub fn backup(store: &Store, folder_text: &str, now: Timestamp) -> Result<PathBuf> {
    let path = folder(folder_text)?.join(format!("tracks-backup-{}.db", stamp(now)));
    store.backup_to(&path)?;
    Ok(path)
}

/// The folder beside the database where safety copies are kept.
pub fn backups_folder(db_path: &Path) -> PathBuf {
    db_path.parent().unwrap_or(Path::new(".")).join("backups")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFile {
    pub path: PathBuf,
    pub info: BackupInfo,
}

/// The Tracks backups in the given folders, newest name first. Files that are
/// not intact Tracks databases are left out, as is the live database.
pub fn list_backups(folders: &[PathBuf], db_path: Option<&Path>) -> Vec<BackupFile> {
    let live = db_path.and_then(|path| path.canonicalize().ok());
    let mut found: Vec<BackupFile> = Vec::new();
    for dir in folders {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let is_db = path.extension().is_some_and(|ext| ext == "db");
            let canonical = path.canonicalize().ok();
            if !is_db
                || canonical == live
                || found
                    .iter()
                    .any(|f| f.path.canonicalize().ok() == canonical)
            {
                continue;
            }
            if let Ok(info) = inspect_backup(&path) {
                found.push(BackupFile { path, info });
            }
        }
    }
    found.sort_by(|a, b| b.path.file_name().cmp(&a.path.file_name()));
    found
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub info: BackupInfo,
    /// Where the contents from before the restore were saved. `None` only for
    /// a database that is not a file.
    pub previous: Option<PathBuf>,
}

/// Replace the database's contents with a backup. The current contents are
/// saved beside the database first; if that fails nothing is restored.
pub fn restore(
    store: &mut Store,
    db_path: Option<&Path>,
    file_text: &str,
    now: Timestamp,
) -> Result<Restored> {
    let file = PathBuf::from(file_text.trim());
    if !file.is_file() {
        bail!("{:?} is not a file", file_text.trim());
    }
    inspect_backup(&file)?;
    let previous = match db_path {
        Some(db_path) => {
            let dir = backups_folder(db_path);
            std::fs::create_dir_all(&dir)
                .with_context(|| format!("could not create {}", dir.display()))?;
            let safety = dir.join(format!("before-restore-{}.db", stamp(now)));
            store.backup_to(&safety)?;
            Some(safety)
        }
        None => None,
    };
    let info = store.restore_from(&file)?;
    Ok(Restored { info, previous })
}

// ---- daily backups --------------------------------------------------------------

/// The date in a daily backup's file name, such as `daily-2026-11-16.db`.
fn daily_date(path: &Path) -> Option<jiff::civil::Date> {
    path.file_name()?
        .to_str()?
        .strip_prefix("daily-")?
        .strip_suffix(".db")?
        .parse()
        .ok()
}

/// Make today's backup in `backups/` beside the database unless it is already
/// there, then delete the oldest daily backups beyond `keep`. Only files this
/// function named are ever deleted. Returns the new backup, if one was made.
pub fn daily_backup(
    store: &Store,
    db_path: &Path,
    keep: u32,
    now: Timestamp,
) -> Result<Option<PathBuf>> {
    let today = store.clock()?.date(now);
    let dir = backups_folder(db_path);
    let target = dir.join(format!("daily-{today}.db"));
    if target.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    store.backup_to(&target)?;

    let mut dailies: Vec<PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("could not read {}", dir.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| daily_date(path).is_some())
        .collect();
    // Newest first; the names sort by date.
    dailies.sort_by(|a, b| b.cmp(a));
    for old in dailies.into_iter().skip(keep.max(1) as usize) {
        std::fs::remove_file(&old)
            .with_context(|| format!("could not remove {}", old.display()))?;
    }
    Ok(Some(target))
}
