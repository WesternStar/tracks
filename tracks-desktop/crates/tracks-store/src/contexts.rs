//! Context operations.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use tracks_core::context::validate_name;
use tracks_core::{Context, Todo, time};

use crate::rows::{CONTEXT_COLUMNS, RawContext, load_context};
use crate::tags::delete_unused_tags;
use crate::todos::release_all_unblocked;
use crate::{Result, Store, StoreError};

pub(crate) fn save_context(conn: &Connection, context: &Context) -> Result<()> {
    conn.execute(
        "UPDATE contexts SET name = ?2, position = ?3, state = ?4, updated_at = ?5 WHERE id = ?1",
        params![
            context.id,
            context.name,
            context.position,
            context.state.as_str(),
            time::to_db(context.updated_at)
        ],
    )?;
    Ok(())
}

/// Active todos in the context that are not hidden by their project. This is
/// what guards closing a context.
fn has_active_todos(conn: &Connection, context: &Context) -> Result<bool> {
    // In a hidden context every todo is hidden, so none count.
    if context.state == tracks_core::ContextState::Hidden {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM todos LEFT JOIN projects ON projects.id = todos.project_id
              WHERE todos.context_id = ?1 AND todos.state = 'active'
                AND (projects.id IS NULL OR projects.state <> 'hidden'))",
        [context.id],
        |row| row.get(0),
    )?)
}

impl Store {
    pub fn context(&self, id: i64) -> Result<Context> {
        load_context(&self.conn, id)
    }

    /// Look a context up by name, ignoring case.
    pub fn context_by_name(&self, name: &str) -> Result<Option<Context>> {
        let sql = format!("SELECT {CONTEXT_COLUMNS} FROM contexts WHERE name = ?1");
        self.conn
            .query_row(&sql, [name.trim()], RawContext::read)
            .optional()?
            .map(RawContext::into_context)
            .transpose()
    }

    /// Create a context at the bottom of the list. Names are unique ignoring case.
    pub fn create_context(&mut self, name: &str, now: Timestamp) -> Result<Context> {
        let name = name.trim();
        validate_name(name)?;
        if self.context_by_name(name)?.is_some() {
            return Err(StoreError::NameTaken {
                kind: "context",
                name: name.to_owned(),
            });
        }
        self.conn.execute(
            "INSERT INTO contexts (name, position, state, created_at, updated_at)
             VALUES (?1, (SELECT coalesce(max(position), 0) + 1 FROM contexts), 'active', ?2, ?2)",
            params![name, time::to_db(now)],
        )?;
        load_context(&self.conn, self.conn.last_insert_rowid())
    }

    pub fn hide_context(&mut self, id: i64, now: Timestamp) -> Result<Context> {
        let mut context = load_context(&self.conn, id)?;
        context.hide(now)?;
        save_context(&self.conn, &context)?;
        load_context(&self.conn, id)
    }

    pub fn activate_context(&mut self, id: i64, now: Timestamp) -> Result<Context> {
        let mut context = load_context(&self.conn, id)?;
        context.activate(now)?;
        save_context(&self.conn, &context)?;
        load_context(&self.conn, id)
    }

    /// Close a context. Refused while it still has active todos.
    pub fn close_context(&mut self, id: i64, now: Timestamp) -> Result<Context> {
        let tx = self.conn.transaction()?;
        let mut context = load_context(&tx, id)?;
        let busy = has_active_todos(&tx, &context)?;
        context.close(now, busy)?;
        save_context(&tx, &context)?;
        tx.commit()?;
        load_context(&self.conn, id)
    }

    /// Delete a context together with its todos and recurring todos.
    ///
    /// Todos elsewhere that were waiting only on the deleted todos are
    /// released; they are returned.
    pub fn delete_context(&mut self, id: i64, now: Timestamp) -> Result<Vec<Todo>> {
        let tx = self.conn.transaction()?;
        load_context(&tx, id)?;
        tx.execute("DELETE FROM contexts WHERE id = ?1", [id])?;
        delete_unused_tags(&tx)?;
        let released = release_all_unblocked(&tx, now)?;
        tx.commit()?;
        Ok(released)
    }
}
