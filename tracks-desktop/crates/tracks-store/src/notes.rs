//! Project notes.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Row, params};
use tracks_core::{Note, time};

use crate::rows::{load_project, timestamp};
use crate::{Result, Store, StoreError};

const NOTE_COLUMNS: &str = "id, project_id, body, created_at, updated_at";

struct RawNote {
    id: i64,
    project_id: i64,
    body: String,
    created_at: String,
    updated_at: String,
}

impl RawNote {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            project_id: row.get(1)?,
            body: row.get(2)?,
            created_at: row.get(3)?,
            updated_at: row.get(4)?,
        })
    }

    fn into_note(self) -> Result<Note> {
        Ok(Note {
            id: self.id,
            project_id: self.project_id,
            body: self.body,
            created_at: timestamp("notes", "created_at", self.id, &self.created_at)?,
            updated_at: timestamp("notes", "updated_at", self.id, &self.updated_at)?,
        })
    }
}

/// Run `SELECT <columns> FROM notes <tail>`.
pub(crate) fn query_notes(
    conn: &Connection,
    tail: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<Note>> {
    let mut stmt = conn.prepare(&format!("SELECT {NOTE_COLUMNS} FROM notes {tail}"))?;
    let raw = stmt
        .query_map(params, RawNote::read)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter().map(RawNote::into_note).collect()
}

fn load_note(conn: &Connection, id: i64) -> Result<Note> {
    conn.query_row(
        &format!("SELECT {NOTE_COLUMNS} FROM notes WHERE id = ?1"),
        [id],
        RawNote::read,
    )
    .optional()?
    .ok_or(StoreError::NotFound { kind: "note", id })?
    .into_note()
}

fn validate_body(body: &str) -> Result<()> {
    if body.trim().is_empty() {
        return Err(StoreError::BlankNote);
    }
    Ok(())
}

impl Store {
    pub fn note(&self, id: i64) -> Result<Note> {
        load_note(&self.conn, id)
    }

    /// A project's notes, newest first.
    pub fn project_notes(&self, project_id: i64) -> Result<Vec<Note>> {
        load_project(&self.conn, project_id)?;
        query_notes(
            &self.conn,
            "WHERE project_id = ?1 ORDER BY created_at DESC, id DESC",
            [project_id],
        )
    }

    /// Every note, newest first.
    pub fn notes(&self) -> Result<Vec<Note>> {
        query_notes(&self.conn, "ORDER BY created_at DESC, id DESC", [])
    }

    pub fn add_note(&mut self, project_id: i64, body: &str, now: Timestamp) -> Result<Note> {
        validate_body(body)?;
        load_project(&self.conn, project_id)?;
        self.conn.execute(
            "INSERT INTO notes (project_id, body, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![project_id, body, time::to_db(now)],
        )?;
        load_note(&self.conn, self.conn.last_insert_rowid())
    }

    pub fn update_note(&mut self, id: i64, body: &str, now: Timestamp) -> Result<Note> {
        validate_body(body)?;
        load_note(&self.conn, id)?;
        self.conn.execute(
            "UPDATE notes SET body = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, body, time::to_db(now)],
        )?;
        load_note(&self.conn, id)
    }

    pub fn delete_note(&mut self, id: i64) -> Result<()> {
        load_note(&self.conn, id)?;
        self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }
}
