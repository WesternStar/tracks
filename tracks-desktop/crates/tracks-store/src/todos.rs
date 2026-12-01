//! Todo operations: the multi-row effects around the state machine in
//! `tracks_core::todo`.
//!
//! Completing, reopening, blocking and deleting a todo each touch other rows:
//! successors are unblocked or blocked, and a recurring series may produce its
//! next todo. Every operation here runs in one transaction, so those effects
//! land together or not at all.

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use rusqlite::{Connection, params};
use tracks_core::tags::{format_tag_list, parse_tag_list};
use tracks_core::todo::{TodoError, initial_state, validate_text};
use tracks_core::{Project, Todo, TodoState, UserClock, time};

use crate::prefs::load_clock;
use crate::projects::{NewProject, insert_project};
use crate::recurring::next_after;
use crate::rows::{TODO_COLUMNS, load_context, load_project, load_todo, query_todos};
use crate::tags::{Tagged, delete_unused_tags, replace_tags, tag_names};
use crate::{Result, Store, StoreError};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewTodo {
    pub description: String,
    pub notes: Option<String>,
    /// May be left out when the project has a default context.
    pub context_id: Option<i64>,
    pub project_id: Option<i64>,
    /// Calendar dates in the user's time zone.
    pub due: Option<Date>,
    pub show_from: Option<Date>,
    /// Comma-separated. `None` takes the project's default tags, if any.
    pub tags: Option<String>,
    pub starred: bool,
}

impl NewTodo {
    pub fn new(description: impl Into<String>, context_id: i64) -> Self {
        Self {
            description: description.into(),
            context_id: Some(context_id),
            ..Self::default()
        }
    }
}

/// What completing a todo did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completed {
    pub todo: Todo,
    /// Todos that were waiting on this one and are now unblocked.
    pub unblocked: Vec<Todo>,
    /// The next todo of the recurring series, if one was generated.
    pub next_recurring: Option<Todo>,
}

/// What reopening a completed todo did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reopened {
    pub todo: Todo,
    /// Successors that are blocked again.
    pub blocked: Vec<Todo>,
}

/// What deleting a todo did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted {
    pub unblocked: Vec<Todo>,
    pub next_recurring: Option<Todo>,
}

pub(crate) struct TodoInsert<'a> {
    pub context_id: i64,
    pub project_id: Option<i64>,
    pub description: &'a str,
    pub notes: Option<&'a str>,
    pub state: TodoState,
    pub starred: bool,
    pub due: Option<Timestamp>,
    pub show_from: Option<Timestamp>,
    pub recurring_todo_id: Option<i64>,
}

pub(crate) fn insert_todo(conn: &Connection, todo: &TodoInsert<'_>, now: Timestamp) -> Result<i64> {
    conn.execute(
        "INSERT INTO todos (context_id, project_id, description, notes, state, starred, due,
                            show_from, recurring_todo_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
        params![
            todo.context_id,
            todo.project_id,
            todo.description,
            todo.notes,
            todo.state.as_str(),
            todo.starred,
            todo.due.map(time::to_db),
            todo.show_from.map(time::to_db),
            todo.recurring_todo_id,
            time::to_db(now),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn save_todo(conn: &Connection, todo: &Todo) -> Result<()> {
    conn.execute(
        "UPDATE todos
            SET context_id = ?2, project_id = ?3, description = ?4, notes = ?5, state = ?6,
                starred = ?7, due = ?8, show_from = ?9, completed_at = ?10,
                recurring_todo_id = ?11, updated_at = ?12
          WHERE id = ?1",
        params![
            todo.id,
            todo.context_id,
            todo.project_id,
            todo.description,
            todo.notes,
            todo.state.as_str(),
            todo.starred,
            todo.due.map(time::to_db),
            todo.show_from.map(time::to_db),
            todo.completed_at.map(time::to_db),
            todo.recurring_todo_id,
            time::to_db(todo.updated_at),
        ],
    )?;
    Ok(())
}

fn has_uncompleted_predecessors(conn: &Connection, todo_id: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM dependencies d JOIN todos p ON p.id = d.predecessor_id
              WHERE d.successor_id = ?1 AND p.state <> 'completed')",
        [todo_id],
        |row| row.get(0),
    )?)
}

/// True when `candidate` is `todo` itself or can be reached from it by
/// following successor links. Making `candidate` a predecessor of `todo` would
/// then close a loop.
fn is_successor(conn: &Connection, todo_id: i64, candidate: i64) -> Result<bool> {
    Ok(conn.query_row(
        "WITH RECURSIVE reach (id) AS (
             SELECT ?1
             UNION
             SELECT d.successor_id FROM dependencies d JOIN reach ON d.predecessor_id = reach.id)
         SELECT EXISTS (SELECT 1 FROM reach WHERE id = ?2)",
        params![todo_id, candidate],
        |row| row.get(0),
    )?)
}

fn successor_ids(conn: &Connection, todo_id: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT successor_id FROM dependencies WHERE predecessor_id = ?1 ORDER BY successor_id",
    )?;
    let ids = stmt
        .query_map([todo_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// Activate each of `candidates` that is pending with nothing left to wait
/// for. Returns the todos that changed.
fn release_unblocked(conn: &Connection, candidates: &[i64], now: Timestamp) -> Result<Vec<Todo>> {
    let mut released = Vec::new();
    for &id in candidates {
        let mut todo = load_todo(conn, id)?;
        if todo.state == TodoState::Pending && !has_uncompleted_predecessors(conn, id)? {
            todo.activate(now, false)?;
            save_todo(conn, &todo)?;
            released.push(load_todo(conn, id)?);
        }
    }
    Ok(released)
}

/// Release every pending todo that no longer waits on anything. Used after
/// bulk deletes, where the predecessors went away by cascade.
pub(crate) fn release_all_unblocked(conn: &Connection, now: Timestamp) -> Result<Vec<Todo>> {
    let mut stmt = conn.prepare("SELECT id FROM todos WHERE state = 'pending' ORDER BY id")?;
    let pending: Vec<i64> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    release_unblocked(conn, &pending, now)
}

/// Delete one todo, unblock what waited on it, and let its recurring series
/// continue. Shared by `delete_todo` and `todo_to_project`.
fn remove_todo(
    conn: &Connection,
    todo: &Todo,
    now: Timestamp,
    clock: &UserClock,
) -> Result<Deleted> {
    let successors = successor_ids(conn, todo.id)?;
    conn.execute("DELETE FROM todos WHERE id = ?1", [todo.id])?;
    delete_unused_tags(conn)?;
    let unblocked = release_unblocked(conn, &successors, now)?;
    let next_recurring = next_after(conn, todo, now, clock)?;
    Ok(Deleted {
        unblocked,
        next_recurring,
    })
}

impl Store {
    pub fn todo(&self, id: i64) -> Result<Todo> {
        load_todo(&self.conn, id)
    }

    /// Todos in one state, oldest first.
    pub fn todos_in_state(&self, state: TodoState) -> Result<Vec<Todo>> {
        let sql = format!(
            "SELECT {TODO_COLUMNS} FROM todos WHERE todos.state = ?1
              ORDER BY todos.created_at, todos.id"
        );
        query_todos(&self.conn, &sql, [state.as_str()])
    }

    /// Ids of the todos this one waits on.
    pub fn predecessor_ids(&self, todo_id: i64) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT predecessor_id FROM dependencies WHERE successor_id = ?1
              ORDER BY predecessor_id",
        )?;
        let ids = stmt
            .query_map([todo_id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Whether the todo is hidden from the home view by its context or project.
    pub fn is_todo_hidden(&self, todo_id: i64) -> Result<bool> {
        load_todo(&self.conn, todo_id)?;
        Ok(self.conn.query_row(
            "SELECT contexts.state = 'hidden' OR coalesce(projects.state = 'hidden', 0)
               FROM todos
               JOIN contexts ON contexts.id = todos.context_id
               LEFT JOIN projects ON projects.id = todos.project_id
              WHERE todos.id = ?1",
            [todo_id],
            |row| row.get(0),
        )?)
    }

    /// Create a todo. It starts deferred when `show_from` is a later day than
    /// today, otherwise active.
    pub fn create_todo(&mut self, new: NewTodo, now: Timestamp) -> Result<Todo> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        validate_text(&new.description, new.notes.as_deref())?;

        let project: Option<Project> =
            new.project_id.map(|id| load_project(&tx, id)).transpose()?;
        let context_id = new
            .context_id
            .or_else(|| project.as_ref().and_then(|p| p.default_context_id))
            .ok_or(StoreError::ContextRequired)?;
        load_context(&tx, context_id)?;

        if new.show_from.is_some_and(|day| day < clock.date(now)) {
            return Err(TodoError::ShowFromInPast.into());
        }
        let show_from = new.show_from.map(|day| clock.start_of_day(day));

        let id = insert_todo(
            &tx,
            &TodoInsert {
                context_id,
                project_id: new.project_id,
                description: &new.description,
                notes: new.notes.as_deref(),
                state: initial_state(show_from, now, &clock),
                starred: new.starred,
                due: new.due.map(|day| clock.start_of_day(day)),
                show_from,
                recurring_todo_id: None,
            },
            now,
        )?;

        let tags = new.tags.or_else(|| project.and_then(|p| p.default_tags));
        if let Some(tags) = tags {
            replace_tags(&tx, Tagged::Todo, id, &parse_tag_list(&tags), now)?;
        }
        let todo = load_todo(&tx, id)?;
        tx.commit()?;
        Ok(todo)
    }

    /// Mark a todo done. Todos that waited only on it are unblocked, and if it
    /// came from a recurring series the next one may be generated.
    pub fn complete_todo(&mut self, id: i64, now: Timestamp) -> Result<Completed> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        let mut todo = load_todo(&tx, id)?;
        todo.complete(now)?;
        save_todo(&tx, &todo)?;

        let unblocked = release_unblocked(&tx, &successor_ids(&tx, id)?, now)?;
        // Uses the dates as they are after completing: leaving `deferred`
        // cleared show_from, exactly as Rails sees it at this point.
        let next_recurring = next_after(&tx, &todo, now, &clock)?;

        let todo = load_todo(&tx, id)?;
        tx.commit()?;
        Ok(Completed {
            todo,
            unblocked,
            next_recurring,
        })
    }

    /// Undo a completion. The todo becomes active, or pending if it has
    /// uncompleted predecessors. Successors that had been released are blocked
    /// again.
    pub fn reopen_todo(&mut self, id: i64, now: Timestamp) -> Result<Reopened> {
        let tx = self.conn.transaction()?;
        let mut todo = load_todo(&tx, id)?;
        if !todo.is_completed() {
            return Err(TodoError::InvalidTransition {
                event: tracks_core::todo::TodoEvent::Activate,
                from: todo.state,
                reason: Some("only a completed todo can be reopened"),
            }
            .into());
        }
        todo.activate(now, has_uncompleted_predecessors(&tx, id)?)?;
        save_todo(&tx, &todo)?;

        let mut blocked = Vec::new();
        for successor_id in successor_ids(&tx, id)? {
            let mut successor = load_todo(&tx, successor_id)?;
            if matches!(successor.state, TodoState::Active | TodoState::Deferred) {
                successor.block(now)?;
                save_todo(&tx, &successor)?;
                blocked.push(load_todo(&tx, successor_id)?);
            }
        }

        let todo = load_todo(&tx, id)?;
        tx.commit()?;
        Ok(Reopened { todo, blocked })
    }

    /// Set or clear the show-from date. A later day than today moves an active
    /// todo to the tickler; clearing it brings a deferred todo back.
    pub fn set_show_from(
        &mut self,
        id: i64,
        show_from: Option<Date>,
        now: Timestamp,
    ) -> Result<Todo> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        let mut todo = load_todo(&tx, id)?;
        todo.set_show_from(show_from.map(|day| clock.start_of_day(day)), now, &clock)?;
        todo.updated_at = now;
        save_todo(&tx, &todo)?;
        tx.commit()?;
        load_todo(&self.conn, id)
    }

    /// Push the show-from date `days` later, counting from the current
    /// show-from date or from today.
    pub fn defer_todo(&mut self, id: i64, days: i64, now: Timestamp) -> Result<Todo> {
        let clock = load_clock(&self.conn)?;
        let todo = load_todo(&self.conn, id)?;
        let base = todo
            .show_from
            .map_or_else(|| clock.date(now), |ts| clock.date(ts));
        let target = base
            .checked_add(days.days())
            .map_err(|e| StoreError::invalid("todos", "show_from", id, e))?;
        self.set_show_from(id, Some(target), now)
    }

    /// Bring every deferred todo whose show-from time has come back to active.
    /// Run at start-up and periodically. Returns the todos that changed.
    pub fn activate_ready_todos(&mut self, now: Timestamp) -> Result<Vec<Todo>> {
        let tx = self.conn.transaction()?;
        let sql = format!(
            "SELECT {TODO_COLUMNS} FROM todos
              WHERE todos.state = 'deferred' AND todos.show_from <= ?1
              ORDER BY todos.show_from, todos.id"
        );
        let ready = query_todos(&tx, &sql, [time::to_db(now)])?;
        let mut activated = Vec::with_capacity(ready.len());
        for mut todo in ready {
            todo.activate(now, false)?;
            save_todo(&tx, &todo)?;
            activated.push(load_todo(&tx, todo.id)?);
        }
        tx.commit()?;
        Ok(activated)
    }

    /// Make `successor_id` wait on `predecessor_id`. The successor becomes
    /// pending.
    pub fn add_predecessor(
        &mut self,
        successor_id: i64,
        predecessor_id: i64,
        now: Timestamp,
    ) -> Result<Todo> {
        let tx = self.conn.transaction()?;
        let mut successor = load_todo(&tx, successor_id)?;
        let predecessor = load_todo(&tx, predecessor_id)?;
        if predecessor.is_completed() {
            return Err(StoreError::PredecessorCompleted {
                predecessor: predecessor_id,
            });
        }
        if is_successor(&tx, successor_id, predecessor_id)? {
            return Err(StoreError::CircularDependency {
                successor: successor_id,
                predecessor: predecessor_id,
            });
        }
        if successor.state != TodoState::Pending {
            successor.block(now)?;
            save_todo(&tx, &successor)?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO dependencies (predecessor_id, successor_id) VALUES (?1, ?2)",
            params![predecessor_id, successor_id],
        )?;
        let successor = load_todo(&tx, successor_id)?;
        tx.commit()?;
        Ok(successor)
    }

    /// Stop `successor_id` waiting on `predecessor_id`. If nothing uncompleted
    /// is left to wait for, the successor is released.
    ///
    /// Rails releases only when no predecessor of any kind remains, which can
    /// strand a todo behind predecessors that are all completed. This releases
    /// it in that case too.
    pub fn remove_predecessor(
        &mut self,
        successor_id: i64,
        predecessor_id: i64,
        now: Timestamp,
    ) -> Result<Todo> {
        let tx = self.conn.transaction()?;
        load_todo(&tx, successor_id)?;
        tx.execute(
            "DELETE FROM dependencies WHERE predecessor_id = ?1 AND successor_id = ?2",
            params![predecessor_id, successor_id],
        )?;
        release_unblocked(&tx, &[successor_id], now)?;
        let successor = load_todo(&tx, successor_id)?;
        tx.commit()?;
        Ok(successor)
    }

    /// Delete a todo. Todos that waited only on it are unblocked, and a
    /// recurring series it belonged to may produce its next todo.
    pub fn delete_todo(&mut self, id: i64, now: Timestamp) -> Result<Deleted> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        let todo = load_todo(&tx, id)?;
        let deleted = remove_todo(&tx, &todo, now, &clock)?;
        tx.commit()?;
        Ok(deleted)
    }

    pub fn set_starred(&mut self, id: i64, starred: bool, now: Timestamp) -> Result<Todo> {
        let mut todo = load_todo(&self.conn, id)?;
        todo.starred = starred;
        todo.updated_at = now;
        save_todo(&self.conn, &todo)?;
        load_todo(&self.conn, id)
    }

    pub fn toggle_star(&mut self, id: i64, now: Timestamp) -> Result<Todo> {
        let starred = load_todo(&self.conn, id)?.starred;
        self.set_starred(id, !starred, now)
    }

    /// Turn a todo into a project: the description becomes the name, the notes
    /// the description, the context the default context, and the tags the
    /// default tags. The todo is deleted. Port of `lib/project_from_todo.rb`.
    pub fn todo_to_project(&mut self, id: i64, now: Timestamp) -> Result<Project> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        let todo = load_todo(&tx, id)?;
        let tags = tag_names(&tx, Tagged::Todo, id)?;
        let project_id = insert_project(
            &tx,
            &NewProject {
                name: todo.description.clone(),
                description: todo.notes.clone(),
                default_context_id: Some(todo.context_id),
                default_tags: (!tags.is_empty()).then(|| format_tag_list(&tags)),
            },
            now,
        )?;
        remove_todo(&tx, &todo, now, &clock)?;
        let project = load_project(&tx, project_id)?;
        tx.commit()?;
        Ok(project)
    }
}
