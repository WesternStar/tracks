//! SQLite persistence for Tracks.
//!
//! [`Store`] owns the one connection the app uses. Opening a store always
//! brings the schema up to date, so callers never see an old schema.

mod backup;
mod contexts;
mod demo;
mod edits;
mod error;
mod export;
mod migrations;
mod notes;
mod prefs;
mod projects;
mod queries;
mod recurring;
mod rows;
pub mod seed;
mod stats;
pub mod sync;
mod tags;
mod todos;

use std::path::Path;

use rusqlite::Connection;

pub use backup::{BackupInfo, inspect_backup};
pub use edits::{ProjectEdit, TodoEdit};
pub use error::StoreError;
pub use prefs::{DueStyle, Preferences, Theme};
pub use projects::{NewProject, ProjectStatus};
pub use queries::{
    CalendarView, ContextTodos, DoneView, Page, ReviewView, SearchResults, TodoFilter, TodoOrder,
    Visibility,
};
pub use recurring::{MAX_RECURRING_DESCRIPTION_LENGTH, NewRecurringTodo};
pub use stats::{NamedCount, Period, RecentCounts, Running, Totals};
pub use todos::{Completed, Deleted, NewTodo, Reopened};

pub type Result<T> = std::result::Result<T, StoreError>;

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Open the database at `path`, creating it if needed, and migrate it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let conn = Connection::open(path)?;
        // WAL keeps readers and the writer from blocking each other and
        // survives a crash mid-write. It is a property of the file, so it is
        // only set for on-disk databases.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // An upgrade rewrites the schema in place; keep a copy of the old one.
        backup::backup_before_upgrade(&conn, path)?;
        Self::prepare(conn)
    }

    /// A private in-memory database, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Self> {
        // Off by default in SQLite, and per-connection. The schema relies on
        // it for every ON DELETE rule.
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrations::migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Schema version, as recorded in SQLite's `user_version`.
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    /// True when no user data has been entered yet.
    /// A number that changes whenever another program changes the database.
    /// Changes made through this store do not move it.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }

    pub fn is_empty(&self) -> Result<bool> {
        let rows: i64 = self.conn.query_row(
            "SELECT (SELECT count(*) FROM contexts) + (SELECT count(*) FROM projects)
                  + (SELECT count(*) FROM todos) + (SELECT count(*) FROM tags)",
            [],
            |row| row.get(0),
        )?;
        Ok(rows == 0)
    }

    /// Direct access for tests and tooling. Application code goes through the
    /// query methods.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}
