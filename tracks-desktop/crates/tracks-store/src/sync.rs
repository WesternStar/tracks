//! The data that syncs between devices, as plain values keyed by uid.
//!
//! A [`Snapshot`] is every synced row: tables of rows, each row a map of field
//! names to values, references between rows given as uids. `tracks-sync` keeps the
//! same shape in an Automerge document. This module is the only place that turns
//! a snapshot into SQL and back.
//!
//! Join rows are keyed by the uids (and, for tags, the case-folded name) they
//! join, so the same link made on two devices is one row.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use jiff::Timestamp;
use rusqlite::types::ValueRef;
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use tracks_core::time;

use crate::tags::delete_unused_tags;
use crate::{Result, Store, StoreError};

/// One field's value. The schema has no floating point or binary columns.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Value {
    Null,
    Int(i64),
    Text(String),
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Value::Text(text.to_owned())
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Int(n)
    }
}

pub type Fields = BTreeMap<String, Value>;
pub type Table = BTreeMap<String, Fields>;

/// Every synced row, by table then key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub tables: BTreeMap<String, Table>,
}

impl Snapshot {
    /// An empty snapshot with every table present.
    pub fn empty() -> Self {
        Self {
            tables: TABLES
                .iter()
                .map(|t| (t.to_string(), Table::new()))
                .collect(),
        }
    }

    pub fn table(&self, name: &str) -> &Table {
        static EMPTY: Table = Table::new();
        self.tables.get(name).unwrap_or(&EMPTY)
    }

    pub fn table_mut(&mut self, name: &str) -> &mut Table {
        self.tables.entry(name.to_owned()).or_default()
    }
}

/// A field of an entity table and the column it comes from.
pub struct Column {
    /// Name in the snapshot.
    pub field: &'static str,
    /// Name in SQLite.
    pub column: &'static str,
    /// For a reference, the table it points into; the value is that row's uid.
    pub refers_to: Option<&'static str>,
}

const fn col(name: &'static str) -> Column {
    Column {
        field: name,
        column: name,
        refers_to: None,
    }
}

const fn reference(field: &'static str, column: &'static str, table: &'static str) -> Column {
    Column {
        field,
        column,
        refers_to: Some(table),
    }
}

/// A table whose rows have a uid.
pub struct EntityTable {
    pub name: &'static str,
    pub columns: &'static [Column],
}

impl EntityTable {
    pub fn column(&self, field: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.field == field)
    }
}

pub const CONTEXTS: &str = "contexts";
pub const PROJECTS: &str = "projects";
pub const RECURRING_TODOS: &str = "recurring_todos";
pub const TODOS: &str = "todos";
pub const NOTES: &str = "notes";
pub const TODO_TAGS: &str = "todo_tags";
pub const RECURRING_TODO_TAGS: &str = "recurring_todo_tags";
pub const DEPENDENCIES: &str = "dependencies";
pub const PREFERENCES: &str = "preferences";
/// The key of the one row in [`PREFERENCES`].
pub const PREFERENCES_KEY: &str = "main";

/// Every synced table, in an order where a table only refers to earlier ones.
pub const TABLES: [&str; 9] = [
    CONTEXTS,
    PROJECTS,
    RECURRING_TODOS,
    TODOS,
    NOTES,
    TODO_TAGS,
    RECURRING_TODO_TAGS,
    DEPENDENCIES,
    PREFERENCES,
];

/// The entity tables, parents before children.
pub const ENTITY_TABLES: [EntityTable; 5] = [
    EntityTable {
        name: CONTEXTS,
        columns: &[
            col("name"),
            col("position"),
            col("state"),
            col("created_at"),
            col("updated_at"),
        ],
    },
    EntityTable {
        name: PROJECTS,
        columns: &[
            col("name"),
            col("description"),
            col("position"),
            col("state"),
            reference("default_context", "default_context_id", CONTEXTS),
            col("default_tags"),
            col("completed_at"),
            col("last_reviewed"),
            col("created_at"),
            col("updated_at"),
        ],
    },
    EntityTable {
        name: RECURRING_TODOS,
        columns: &[
            reference("context", "context_id", CONTEXTS),
            reference("project", "project_id", PROJECTS),
            col("description"),
            col("notes"),
            col("state"),
            col("start_from"),
            col("ends_on"),
            col("end_date"),
            col("number_of_occurrences"),
            col("occurrences_count"),
            col("target"),
            col("show_from_delta"),
            col("show_always"),
            col("period"),
            col("interval"),
            col("only_work_days"),
            col("weekdays"),
            col("by_weekday"),
            col("day_of_month"),
            col("month"),
            col("ordinal"),
            col("weekday"),
            col("completed_at"),
            col("created_at"),
            col("updated_at"),
        ],
    },
    EntityTable {
        name: TODOS,
        columns: &[
            reference("context", "context_id", CONTEXTS),
            reference("project", "project_id", PROJECTS),
            col("description"),
            col("notes"),
            col("state"),
            col("starred"),
            col("due"),
            col("show_from"),
            col("completed_at"),
            reference("recurring_todo", "recurring_todo_id", RECURRING_TODOS),
            col("created_at"),
            col("updated_at"),
        ],
    },
    EntityTable {
        name: NOTES,
        columns: &[
            reference("project", "project_id", PROJECTS),
            col("body"),
            col("created_at"),
            col("updated_at"),
        ],
    },
];

pub fn entity_table(name: &str) -> Option<&'static EntityTable> {
    ENTITY_TABLES.iter().find(|t| t.name == name)
}

/// A tag join table: which entity table owns the link, and the field names.
pub struct TagJoin {
    pub name: &'static str,
    pub owner_table: &'static str,
    pub owner_field: &'static str,
    owner_column: &'static str,
}

pub const TAG_JOINS: [TagJoin; 2] = [
    TagJoin {
        name: TODO_TAGS,
        owner_table: TODOS,
        owner_field: "todo",
        owner_column: "todo_id",
    },
    TagJoin {
        name: RECURRING_TODO_TAGS,
        owner_table: RECURRING_TODOS,
        owner_field: "recurring_todo",
        owner_column: "recurring_todo_id",
    },
];

/// Preferences that describe the user's data and habits. The rest (theme,
/// hotkey, tray, editor, backups, notifications) belong to the device.
pub const SYNCED_PREFERENCES: [&str; 14] = [
    "date_format",
    "title_date_format",
    "time_zone",
    "week_starts",
    "show_number_completed",
    "staleness_starts",
    "review_period",
    "due_style",
    "verbose_action_descriptors",
    "show_project_on_todo_done",
    "show_completed_projects_in_sidebar",
    "show_hidden_projects_in_sidebar",
    "show_hidden_contexts_in_sidebar",
    "locale",
];

/// The key of a tag link: the owner's uid and the tag name folded the way
/// SQLite's NOCASE folds it, so one tag spelt two ways is one link.
pub fn tag_link_key(owner_uid: &str, tag: &str) -> String {
    format!("{owner_uid}/{}", tag.to_ascii_lowercase())
}

pub fn dependency_key(predecessor_uid: &str, successor_uid: &str) -> String {
    format!("{predecessor_uid}/{successor_uid}")
}

/// `sync_state` key for the document heads SQLite last matched.
pub const APPLIED_HEADS: &str = "applied_heads";
/// `sync_state` key set after a restore: the next sync should treat the restored
/// data as the user's change to whatever the document holds now.
pub const REBASE: &str = "rebase";

fn read_value(value: ValueRef<'_>) -> rusqlite::Result<Value> {
    Ok(match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => Value::Int(n),
        ValueRef::Text(bytes) => Value::Text(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Real(_) | ValueRef::Blob(_) => {
            return Err(rusqlite::Error::InvalidColumnType(
                0,
                "synced value".into(),
                value.data_type(),
            ));
        }
    })
}

fn to_sql(value: &Value) -> rusqlite::types::Value {
    match value {
        Value::Null => rusqlite::types::Value::Null,
        Value::Int(n) => rusqlite::types::Value::Integer(*n),
        Value::Text(text) => rusqlite::types::Value::Text(text.clone()),
    }
}

fn export(conn: &Connection) -> Result<Snapshot> {
    let mut snapshot = Snapshot::empty();
    for table in &ENTITY_TABLES {
        let select: Vec<String> = table
            .columns
            .iter()
            .map(|c| match c.refers_to {
                Some(target) => {
                    format!("(SELECT uid FROM {target} WHERE id = t.{})", c.column)
                }
                None => format!("t.{}", c.column),
            })
            .collect();
        let sql = format!("SELECT t.uid, {} FROM {} t", select.join(", "), table.name);
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        let out = snapshot.table_mut(table.name);
        while let Some(row) = rows.next()? {
            let uid: String = row.get(0)?;
            let mut fields = Fields::new();
            for (i, c) in table.columns.iter().enumerate() {
                fields.insert(c.field.to_owned(), read_value(row.get_ref(i + 1)?)?);
            }
            out.insert(uid, fields);
        }
    }

    for join in &TAG_JOINS {
        let sql = format!(
            "SELECT o.uid, tags.name FROM {join} j
               JOIN {owner} o ON o.id = j.{owner_column}
               JOIN tags ON tags.id = j.tag_id",
            join = join.name,
            owner = join.owner_table,
            owner_column = join.owner_column,
        );
        let mut stmt = conn.prepare(&sql)?;
        let links = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let out = snapshot.table_mut(join.name);
        for link in links {
            let (owner, tag) = link?;
            out.insert(
                tag_link_key(&owner, &tag),
                Fields::from([
                    (join.owner_field.to_owned(), Value::Text(owner)),
                    ("tag".to_owned(), Value::Text(tag)),
                ]),
            );
        }
    }

    let mut stmt = conn.prepare(
        "SELECT p.uid, s.uid FROM dependencies d
           JOIN todos p ON p.id = d.predecessor_id
           JOIN todos s ON s.id = d.successor_id",
    )?;
    let deps = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let out = snapshot.table_mut(DEPENDENCIES);
    for dep in deps {
        let (predecessor, successor) = dep?;
        out.insert(
            dependency_key(&predecessor, &successor),
            Fields::from([
                ("predecessor".to_owned(), Value::Text(predecessor)),
                ("successor".to_owned(), Value::Text(successor)),
            ]),
        );
    }

    let sql = format!(
        "SELECT {} FROM preferences WHERE id = 1",
        SYNCED_PREFERENCES.join(", ")
    );
    let prefs = conn.query_row(&sql, [], |row| {
        let mut fields = Fields::new();
        for (i, name) in SYNCED_PREFERENCES.iter().enumerate() {
            fields.insert((*name).to_owned(), read_value(row.get_ref(i)?)?);
        }
        Ok(fields)
    })?;
    snapshot
        .table_mut(PREFERENCES)
        .insert(PREFERENCES_KEY.to_owned(), prefs);
    Ok(snapshot)
}

fn invalid(table: &'static str, field: &'static str, reason: impl ToString) -> StoreError {
    StoreError::invalid(table, field, 0, reason)
}

/// uid → id for one table.
fn uid_map(tx: &Transaction<'_>, table: &str) -> Result<HashMap<String, i64>> {
    let mut stmt = tx.prepare(&format!("SELECT uid, id FROM {table}"))?;
    let map = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(map)
}

fn apply(tx: &Transaction<'_>, target: &Snapshot, now: Timestamp) -> Result<()> {
    let current = export(tx)?;
    let mut ids: HashMap<&str, HashMap<String, i64>> = HashMap::new();

    // Names are unique in contexts and projects. A row that is going away or
    // being renamed gives up its name first, so another row can take it.
    for table in [CONTEXTS, PROJECTS] {
        let wanted = target.table(table);
        for (uid, fields) in current.table(table) {
            let keeps_name = wanted
                .get(uid)
                .is_some_and(|w| w.get("name") == fields.get("name"));
            if !keeps_name {
                tx.execute(
                    &format!("UPDATE {table} SET name = '~sync~' || uid WHERE uid = ?1"),
                    [uid],
                )?;
            }
        }
    }

    // Insert and update, parents first, so references resolve.
    for table in &ENTITY_TABLES {
        let existing = uid_map(tx, table.name)?;
        let wanted = target.table(table.name);
        let have = current.table(table.name);
        for (uid, fields) in wanted {
            if have.get(uid) == Some(fields) {
                continue;
            }
            let mut values = Vec::with_capacity(table.columns.len());
            for c in table.columns {
                let value = fields.get(c.field).cloned().unwrap_or(Value::Null);
                let value = match (c.refers_to, value) {
                    (Some(target_table), Value::Text(ref_uid)) => {
                        let id = ids
                            .get(target_table)
                            .and_then(|m| m.get(&ref_uid))
                            .copied()
                            .ok_or_else(|| {
                                invalid(table.name, c.field, format!("no row with uid {ref_uid}"))
                            })?;
                        Value::Int(id)
                    }
                    (_, value) => value,
                };
                values.push(to_sql(&value));
            }
            values.push(rusqlite::types::Value::Text(uid.clone()));
            let columns: Vec<&str> = table.columns.iter().map(|c| c.column).collect();
            if existing.contains_key(uid) {
                let set: Vec<String> = columns
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{c} = ?{}", i + 1))
                    .collect();
                let sql = format!(
                    "UPDATE {} SET {} WHERE uid = ?{}",
                    table.name,
                    set.join(", "),
                    columns.len() + 1
                );
                tx.execute(&sql, params_from_iter(values))?;
            } else {
                let marks: Vec<String> = (1..=columns.len() + 1).map(|i| format!("?{i}")).collect();
                let sql = format!(
                    "INSERT INTO {} ({}, uid) VALUES ({})",
                    table.name,
                    columns.join(", "),
                    marks.join(", ")
                );
                tx.execute(&sql, params_from_iter(values))?;
            }
        }
        ids.insert(table.name, uid_map(tx, table.name)?);
    }

    // Tag links.
    let now_text = time::to_db(now);
    for join in &TAG_JOINS {
        let wanted = target.table(join.name);
        let have = current.table(join.name);
        let owners = &ids[join.owner_table];
        let owner_id = |fields: &Fields| -> Result<i64> {
            let uid = fields
                .get(join.owner_field)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(join.name, join.owner_field, "missing"))?;
            owners
                .get(uid)
                .copied()
                .ok_or_else(|| invalid(join.name, join.owner_field, format!("no row {uid}")))
        };
        for (key, fields) in have {
            if !wanted.contains_key(key) {
                let owner = owner_id(fields)?;
                let tag = fields
                    .get("tag")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                tx.execute(
                    &format!(
                        "DELETE FROM {join} WHERE {owner_column} = ?1
                            AND tag_id = (SELECT id FROM tags WHERE name = ?2)",
                        join = join.name,
                        owner_column = join.owner_column,
                    ),
                    params![owner, tag],
                )?;
            }
        }
        for (key, fields) in wanted {
            if have.contains_key(key) {
                continue;
            }
            let owner = owner_id(fields)?;
            let tag = fields
                .get("tag")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
                .ok_or_else(|| invalid(join.name, "tag", "missing"))?;
            let tag_id: Option<i64> = tx
                .query_row("SELECT id FROM tags WHERE name = ?1", [tag], |row| {
                    row.get(0)
                })
                .optional()?;
            let tag_id = match tag_id {
                Some(id) => id,
                None => {
                    tx.execute(
                        "INSERT INTO tags (name, created_at, updated_at) VALUES (?1, ?2, ?2)",
                        params![tag, now_text],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            tx.execute(
                &format!(
                    "INSERT OR IGNORE INTO {join} ({owner_column}, tag_id) VALUES (?1, ?2)",
                    join = join.name,
                    owner_column = join.owner_column,
                ),
                params![owner, tag_id],
            )?;
        }
    }

    // Dependencies.
    let todos = &ids[TODOS];
    let todo_id = |fields: &Fields, field: &'static str| -> Result<i64> {
        let uid = fields
            .get(field)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(DEPENDENCIES, field, "missing"))?;
        todos
            .get(uid)
            .copied()
            .ok_or_else(|| invalid(DEPENDENCIES, field, format!("no todo {uid}")))
    };
    let wanted = target.table(DEPENDENCIES);
    let have = current.table(DEPENDENCIES);
    for (key, fields) in have {
        if !wanted.contains_key(key) {
            tx.execute(
                "DELETE FROM dependencies WHERE predecessor_id = ?1 AND successor_id = ?2",
                params![
                    todo_id(fields, "predecessor")?,
                    todo_id(fields, "successor")?
                ],
            )?;
        }
    }
    for (key, fields) in wanted {
        if !have.contains_key(key) {
            tx.execute(
                "INSERT OR IGNORE INTO dependencies (predecessor_id, successor_id)
                 VALUES (?1, ?2)",
                params![
                    todo_id(fields, "predecessor")?,
                    todo_id(fields, "successor")?
                ],
            )?;
        }
    }

    // Delete what the target no longer has, children first.
    for table in ENTITY_TABLES.iter().rev() {
        let wanted = target.table(table.name);
        let gone: BTreeSet<&String> = current
            .table(table.name)
            .keys()
            .filter(|uid| !wanted.contains_key(*uid))
            .collect();
        for uid in gone {
            tx.execute(&format!("DELETE FROM {} WHERE uid = ?1", table.name), [uid])?;
        }
    }
    delete_unused_tags(tx)?;

    // Preferences: only fields the target has, so a document from an older
    // version that lacks a preference leaves it alone.
    if let Some(prefs) = target.table(PREFERENCES).get(PREFERENCES_KEY) {
        let current_prefs = current.table(PREFERENCES).get(PREFERENCES_KEY);
        for name in SYNCED_PREFERENCES {
            let Some(value) = prefs.get(name) else {
                continue;
            };
            if current_prefs.and_then(|p| p.get(name)) == Some(value) {
                continue;
            }
            tx.execute(
                &format!("UPDATE preferences SET {name} = ?1 WHERE id = 1"),
                [to_sql(value)],
            )?;
        }
    }
    Ok(())
}

/// What a sync sees of the store, read inside the sync's transaction.
#[derive(Debug, Clone)]
pub struct SyncView {
    /// Every synced row.
    pub local: Snapshot,
    /// The [`APPLIED_HEADS`] value, if any.
    pub applied_heads: Option<String>,
    /// True after a restore; see [`REBASE`].
    pub rebase: bool,
}

/// What a sync decided: the rows the store should hold and the heads they match.
#[derive(Debug, Clone)]
pub struct SyncPlan {
    pub target: Snapshot,
    pub applied_heads: String,
}

impl Store {
    /// Run one sync step atomically. In a single write transaction, which no other
    /// connection can interleave with: read the synced rows, let `plan` decide what
    /// they should become, apply that, record the heads and clear [`REBASE`].
    ///
    /// If `plan` fails nothing changes. Returns whether any synced row changed.
    pub fn sync_with<E>(
        &mut self,
        now: Timestamp,
        plan: impl FnOnce(&SyncView) -> std::result::Result<SyncPlan, E>,
    ) -> std::result::Result<bool, E>
    where
        E: From<StoreError>,
    {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let get = |key: &str| -> Result<Option<String>> {
            Ok(tx
                .query_row(
                    "SELECT value FROM sync_state WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()?)
        };
        let view = SyncView {
            local: export(&tx)?,
            applied_heads: get(APPLIED_HEADS)?,
            rebase: get(REBASE)?.is_some(),
        };
        let plan = plan(&view)?;
        let changed = plan.target != view.local;
        if changed {
            apply(&tx, &plan.target, now)?;
        }
        set_state(&tx, APPLIED_HEADS, Some(&plan.applied_heads))?;
        set_state(&tx, REBASE, None)?;
        tx.commit().map_err(StoreError::from)?;
        Ok(changed)
    }

    /// Every synced row as it is now.
    pub fn sync_snapshot(&self) -> Result<Snapshot> {
        export(&self.conn)
    }

    /// Make the synced rows match `target` exactly, keeping the integer ids of
    /// rows that stay, and record `state` in `sync_state`, all in one
    /// transaction. Rows that do not sync (attachments, device settings) are
    /// left alone, except that deleting a todo deletes its attachments.
    ///
    /// The target must be consistent: every reference resolves, and names are
    /// unique where the schema says so. Otherwise nothing changes.
    pub fn apply_sync_snapshot(
        &mut self,
        target: &Snapshot,
        state: &[(&str, &str)],
        now: Timestamp,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        apply(&tx, target, now)?;
        for (key, value) in state {
            set_state(&tx, key, Some(value))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A sync bookkeeping value.
    pub fn sync_state(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM sync_state WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Set a sync bookkeeping value, or clear it with `None`.
    pub fn set_sync_state(&mut self, key: &str, value: Option<&str>) -> Result<()> {
        set_state(&self.conn, key, value)
    }
}

fn set_state(conn: &Connection, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => conn.execute(
            "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?,
        None => conn.execute("DELETE FROM sync_state WHERE key = ?1", [key])?,
    };
    Ok(())
}

/// After a restore the data is whatever the backup held, and the sync record in
/// it is the backup's. Mark it so the next sync pushes the restored data as a
/// change rather than reading the backup's age as edits made elsewhere.
pub(crate) fn mark_restored(conn: &Connection) -> Result<()> {
    set_state(conn, REBASE, Some("1"))
}
