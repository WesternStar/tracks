//! Backup and restore.
//!
//! A backup is a complete copy of the database in a single SQLite file, taken
//! with SQLite's online backup API so it is consistent even while the app is
//! in use. (Attachment files will be added to backups when attachments are.)
//!
//! Restoring replaces everything in the open database with the backup's
//! contents, then brings the schema up to date in case the backup is older.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};

use crate::migrations::{LATEST_VERSION, migrate};
use crate::{Result, Store, StoreError};

/// SQLite `application_id` of a Tracks database: the bytes "TRKS".
pub(crate) const APPLICATION_ID: i64 = 0x5452_4B53;

/// What a backup file contains, read without changing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupInfo {
    pub schema_version: i64,
    pub todos: u32,
    pub projects: u32,
    pub contexts: u32,
}

fn copy(from: &Connection, to: &mut Connection) -> std::result::Result<(), rusqlite::Error> {
    let backup = Backup::new(from, to)?;
    // 256 pages a step with no pause: the databases are small.
    backup.run_to_completion(256, Duration::ZERO, None)
}

fn bad(path: &Path, reason: impl ToString) -> StoreError {
    StoreError::BadBackup {
        path: path.display().to_string(),
        reason: reason.to_string(),
    }
}

/// Open a backup read-only and check that it is an intact Tracks database this
/// version can read.
fn open_backup(path: &Path) -> Result<(Connection, BackupInfo)> {
    if !path.is_file() {
        return Err(bad(path, "no such file"));
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| bad(path, e))?;
    let pragma = |name: &str| -> std::result::Result<i64, rusqlite::Error> {
        conn.pragma_query_value(None, name, |row| row.get(0))
    };
    // A file that is not SQLite at all fails on the first read.
    let application_id = pragma("application_id").map_err(|_| bad(path, "not a database file"))?;
    if application_id != APPLICATION_ID {
        return Err(bad(path, "not a Tracks database"));
    }
    let schema_version = pragma("user_version").map_err(|e| bad(path, e))?;
    if schema_version < 1 {
        return Err(bad(path, "the database has no schema"));
    }
    if schema_version > LATEST_VERSION {
        return Err(bad(
            path,
            format!(
                "it was made by a newer version of Tracks (schema {schema_version}, \
                 this version reads up to {LATEST_VERSION})"
            ),
        ));
    }
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| bad(path, e))?;
    if integrity != "ok" {
        return Err(bad(path, format!("the file is damaged ({integrity})")));
    }
    let count = |table: &str| -> Result<u32> {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .map_err(|e| bad(path, e))
    };
    let info = BackupInfo {
        schema_version,
        todos: count("todos")?,
        projects: count("projects")?,
        contexts: count("contexts")?,
    };
    Ok((conn, info))
}

/// Read what a backup file contains, checking that it can be restored.
pub fn inspect_backup(path: impl AsRef<Path>) -> Result<BackupInfo> {
    open_backup(path.as_ref()).map(|(_, info)| info)
}

/// Before a schema upgrade changes an existing database, save a copy next to
/// it in `backups/`. Returns the copy's path, or `None` if no upgrade is due.
pub(crate) fn backup_before_upgrade(conn: &Connection, db_path: &Path) -> Result<Option<PathBuf>> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if !(1..LATEST_VERSION).contains(&version) {
        return Ok(None);
    }
    let dir = db_path.parent().unwrap_or(Path::new(".")).join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| StoreError::Backup(e.to_string()))?;
    let stem = db_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("tracks");
    let stamp = Timestamp::now().strftime("%Y%m%dT%H%M%SZ");
    let target = dir.join(format!("{stem}-schema{version}-{stamp}.db"));
    let mut out = Connection::open(&target)?;
    copy(conn, &mut out)?;
    Ok(Some(target))
}

impl Store {
    /// Write a backup to `path`. Refuses to overwrite an existing file.
    pub fn backup_to(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if path.exists() {
            return Err(StoreError::Backup(format!(
                "{} already exists",
                path.display()
            )));
        }
        let mut out = Connection::open(path)?;
        copy(&self.conn, &mut out)?;
        // A backup is a plain single file: no write-ahead log beside it.
        out.pragma_update(None, "journal_mode", "DELETE")?;
        Ok(())
    }

    /// Replace everything in this database with the contents of a backup.
    ///
    /// The backup is checked first; if it is not an intact Tracks database
    /// that this version can read, nothing is changed.
    pub fn restore_from(&mut self, path: impl AsRef<Path>) -> Result<BackupInfo> {
        let path = path.as_ref();
        let (source, info) = open_backup(path)?;
        copy(&source, &mut self.conn)?;
        drop(source);
        // Foreign keys are a connection setting and survive the copy, but the
        // schema may be older than this version expects.
        migrate(&mut self.conn)?;
        crate::sync::mark_restored(&self.conn)?;
        Ok(info)
    }
}
