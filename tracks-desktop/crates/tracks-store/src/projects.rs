//! Project operations.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use tracks_core::project::{TodoCounts, is_blocked, is_stalled, normalize_name, validate_name};
use tracks_core::{Project, ProjectState, Todo, time};

use crate::prefs::{load_clock, load_preferences};
use crate::rows::{PROJECT_COLUMNS, RawProject, load_context, load_project};
use crate::tags::delete_unused_tags;
use crate::todos::release_all_unblocked;
use crate::{Result, Store, StoreError};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewProject {
    pub name: String,
    pub description: Option<String>,
    pub default_context_id: Option<i64>,
    /// Comma-separated tags applied to new todos in the project.
    pub default_tags: Option<String>,
}

impl NewProject {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

/// Where a project stands, for the review screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectStatus {
    pub needs_review: bool,
    /// Has deferred or pending todos but no next action.
    pub blocked: bool,
    /// Active, with nothing to do and nothing waiting.
    pub stalled: bool,
}

pub(crate) fn save_project(conn: &Connection, project: &Project) -> Result<()> {
    conn.execute(
        "UPDATE projects
            SET name = ?2, description = ?3, position = ?4, state = ?5, default_context_id = ?6,
                default_tags = ?7, completed_at = ?8, last_reviewed = ?9, updated_at = ?10
          WHERE id = ?1",
        params![
            project.id,
            project.name,
            project.description,
            project.position,
            project.state.as_str(),
            project.default_context_id,
            project.default_tags,
            project.completed_at.map(time::to_db),
            project.last_reviewed.map(time::to_db),
            time::to_db(project.updated_at),
        ],
    )?;
    Ok(())
}

/// Insert a project at the bottom of the active list, marked as reviewed now.
pub(crate) fn insert_project(conn: &Connection, new: &NewProject, now: Timestamp) -> Result<i64> {
    let name = normalize_name(&new.name);
    validate_name(&name)?;
    let taken: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE name = ?1)",
        [&name],
        |row| row.get(0),
    )?;
    if taken {
        return Err(StoreError::NameTaken {
            kind: "project",
            name,
        });
    }
    if let Some(context_id) = new.default_context_id {
        load_context(conn, context_id)?;
    }
    conn.execute(
        "INSERT INTO projects (name, description, position, state, default_context_id,
                               default_tags, last_reviewed, created_at, updated_at)
         VALUES (?1, ?2,
                 (SELECT coalesce(max(position), 0) + 1 FROM projects WHERE state = 'active'),
                 'active', ?3, ?4, ?5, ?5, ?5)",
        params![
            name,
            new.description,
            new.default_context_id,
            new.default_tags,
            time::to_db(now)
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn todo_counts(conn: &Connection, project_id: i64) -> Result<TodoCounts> {
    Ok(conn.query_row(
        "SELECT
             count(*) FILTER (WHERE todos.state = 'active' AND projects.state <> 'hidden'
                                AND contexts.state <> 'hidden'),
             count(*) FILTER (WHERE todos.state = 'active'),
             count(*) FILTER (WHERE todos.state IN ('deferred', 'pending'))
           FROM todos
           JOIN projects ON projects.id = todos.project_id
           JOIN contexts ON contexts.id = todos.context_id
          WHERE todos.project_id = ?1",
        [project_id],
        |row| {
            Ok(TodoCounts {
                active_visible: row.get(0)?,
                active: row.get(1)?,
                deferred_or_pending: row.get(2)?,
            })
        },
    )?)
}

impl Store {
    pub fn project(&self, id: i64) -> Result<Project> {
        load_project(&self.conn, id)
    }

    pub fn project_by_name(&self, name: &str) -> Result<Option<Project>> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE name = ?1");
        self.conn
            .query_row(&sql, [normalize_name(name)], RawProject::read)
            .optional()?
            .map(RawProject::into_project)
            .transpose()
    }

    /// Every project: active first, then hidden, then completed, each in
    /// display order.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let sql = format!(
            "SELECT {PROJECT_COLUMNS} FROM projects
              ORDER BY CASE state WHEN 'active' THEN 0 WHEN 'hidden' THEN 1 ELSE 2 END,
                       position, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let raw = stmt
            .query_map([], RawProject::read)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raw.into_iter().map(RawProject::into_project).collect()
    }

    pub fn create_project(&mut self, new: NewProject, now: Timestamp) -> Result<Project> {
        let tx = self.conn.transaction()?;
        let id = insert_project(&tx, &new, now)?;
        tx.commit()?;
        load_project(&self.conn, id)
    }

    /// Move a project to another state. Moving to the state it is already in
    /// does nothing. A project that changes state goes to the bottom of its
    /// new list.
    pub fn set_project_state(
        &mut self,
        id: i64,
        state: ProjectState,
        now: Timestamp,
    ) -> Result<Project> {
        let tx = self.conn.transaction()?;
        let mut project = load_project(&tx, id)?;
        if project.state != state {
            project.transition_to(state, now)?;
            project.position = tx.query_row(
                "SELECT coalesce(max(position), 0) + 1 FROM projects WHERE state = ?1 AND id <> ?2",
                params![state.as_str(), id],
                |row| row.get(0),
            )?;
            save_project(&tx, &project)?;
        }
        tx.commit()?;
        load_project(&self.conn, id)
    }

    /// Record that the project was reviewed just now.
    pub fn mark_project_reviewed(&mut self, id: i64, now: Timestamp) -> Result<Project> {
        let mut project = load_project(&self.conn, id)?;
        project.last_reviewed = Some(now);
        project.updated_at = now;
        save_project(&self.conn, &project)?;
        load_project(&self.conn, id)
    }

    pub fn project_status(&self, id: i64, now: Timestamp) -> Result<ProjectStatus> {
        let project = load_project(&self.conn, id)?;
        let prefs = load_preferences(&self.conn)?;
        let clock = load_clock(&self.conn)?;
        let counts = todo_counts(&self.conn, id)?;
        Ok(ProjectStatus {
            needs_review: project.needs_review(now, prefs.review_period, &clock),
            blocked: is_blocked(project.state, counts),
            stalled: is_stalled(project.state, counts),
        })
    }

    /// Delete a project together with its todos and notes.
    ///
    /// Todos elsewhere that were waiting only on the deleted todos are
    /// released; they are returned.
    pub fn delete_project(&mut self, id: i64, now: Timestamp) -> Result<Vec<Todo>> {
        let tx = self.conn.transaction()?;
        load_project(&tx, id)?;
        tx.execute("DELETE FROM projects WHERE id = ?1", [id])?;
        delete_unused_tags(&tx)?;
        let released = release_all_unblocked(&tx, now)?;
        tx.commit()?;
        Ok(released)
    }
}
