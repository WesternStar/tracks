//! Tags on todos and recurring todos.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use tracks_core::tags::parse_tag_list;
use tracks_core::time;

use crate::rows::load_todo;
use crate::{Result, Store};

/// Which join table a tag operation works on.
#[derive(Clone, Copy)]
pub(crate) enum Tagged {
    Todo,
    RecurringTodo,
}

impl Tagged {
    fn table(self) -> &'static str {
        match self {
            Self::Todo => "todo_tags",
            Self::RecurringTodo => "recurring_todo_tags",
        }
    }

    fn owner_column(self) -> &'static str {
        match self {
            Self::Todo => "todo_id",
            Self::RecurringTodo => "recurring_todo_id",
        }
    }
}

/// Tag names on one row, sorted.
pub(crate) fn tag_names(conn: &Connection, kind: Tagged, owner_id: i64) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT tags.name FROM tags JOIN {table} link ON link.tag_id = tags.id
          WHERE link.{owner} = ?1 ORDER BY tags.name",
        table = kind.table(),
        owner = kind.owner_column(),
    );
    let mut stmt = conn.prepare(&sql)?;
    let names = stmt
        .query_map([owner_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names)
}

/// Replace the tags on one row with exactly `names`, creating tags as needed
/// and deleting any tag left with no uses.
pub(crate) fn replace_tags(
    conn: &Connection,
    kind: Tagged,
    owner_id: i64,
    names: &[String],
    now: Timestamp,
) -> Result<()> {
    let (table, owner) = (kind.table(), kind.owner_column());
    conn.execute(
        &format!("DELETE FROM {table} WHERE {owner} = ?1"),
        [owner_id],
    )?;
    for name in names {
        let tag_id = find_or_create_tag(conn, name, now)?;
        conn.execute(
            &format!("INSERT OR IGNORE INTO {table} ({owner}, tag_id) VALUES (?1, ?2)"),
            params![owner_id, tag_id],
        )?;
    }
    delete_unused_tags(conn)?;
    Ok(())
}

fn find_or_create_tag(conn: &Connection, name: &str, now: Timestamp) -> Result<i64> {
    let existing: Option<i64> = conn
        .query_row("SELECT id FROM tags WHERE name = ?1", [name], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO tags (name, created_at, updated_at) VALUES (?1, ?2, ?2)",
        params![name, time::to_db(now)],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Rails deletes a tag when its last tagging goes; this does the same after
/// any operation that can remove a use.
pub(crate) fn delete_unused_tags(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM tags
          WHERE NOT EXISTS (SELECT 1 FROM todo_tags WHERE tag_id = tags.id)
            AND NOT EXISTS (SELECT 1 FROM recurring_todo_tags WHERE tag_id = tags.id)",
        [],
    )?;
    Ok(())
}

impl Store {
    /// The todo's tag names, sorted.
    pub fn todo_tags(&self, todo_id: i64) -> Result<Vec<String>> {
        load_todo(&self.conn, todo_id)?;
        tag_names(&self.conn, Tagged::Todo, todo_id)
    }

    /// Replace the todo's tags with those in a comma-separated list.
    pub fn set_todo_tags(
        &mut self,
        todo_id: i64,
        list: &str,
        now: Timestamp,
    ) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        load_todo(&tx, todo_id)?;
        replace_tags(&tx, Tagged::Todo, todo_id, &parse_tag_list(list), now)?;
        tx.execute(
            "UPDATE todos SET updated_at = ?2 WHERE id = ?1",
            params![todo_id, time::to_db(now)],
        )?;
        let names = tag_names(&tx, Tagged::Todo, todo_id)?;
        tx.commit()?;
        Ok(names)
    }

    /// Ids of todos carrying the named tag.
    pub fn todo_ids_with_tag(&self, name: &str) -> Result<Vec<i64>> {
        let name = tracks_core::tags::normalize_tag_name(name);
        let mut stmt = self.conn.prepare(
            "SELECT link.todo_id FROM todo_tags link JOIN tags ON tags.id = link.tag_id
              WHERE tags.name = ?1 ORDER BY link.todo_id",
        )?;
        let ids = stmt
            .query_map([name], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Every tag name in use, sorted.
    pub fn tags(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT name FROM tags ORDER BY name")?;
        let names = stmt
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names)
    }
}
