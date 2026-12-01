//! Read queries for the views: home, tickler, hidden, done, calendar, review,
//! tag, context, project and search.
//!
//! Ordering follows Rails: open todos are listed with due items first by due
//! date, then by age; completed ones newest first.

use jiff::Timestamp;
use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};
use tracks_core::calendar::{CalendarBounds, DuePeriod};
use tracks_core::done::{DoneBounds, DonePeriod};
use tracks_core::project::{is_blocked, is_stalled};
use tracks_core::tags::normalize_tag_name;
use tracks_core::{Context, ContextState, Note, Project, ProjectState, Todo, TodoState, time};

use crate::notes::query_notes;
use crate::prefs::{load_clock, load_preferences};
use crate::projects::todo_counts;
use crate::rows::{
    CONTEXT_COLUMNS, PROJECT_COLUMNS, RawContext, RawProject, TODO_COLUMNS, query_todos,
};
use crate::{Result, Store};

/// One context and the todos to show under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextTodos {
    pub context: Context,
    pub todos: Vec<Todo>,
}

/// Whether a query includes todos hidden by their context or project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    /// Hidden or not.
    #[default]
    Any,
    /// Only todos whose context and project are not hidden.
    VisibleOnly,
    /// Only todos whose context or project is hidden.
    HiddenOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TodoOrder {
    /// Due items first by due date, then by age.
    #[default]
    DueThenAge,
    CompletedNewestFirst,
    /// By the date a deferred todo returns.
    ShowFrom,
}

/// Conditions for [`Store::find_todos`]. Every condition that is set must
/// hold. The default matches every todo.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TodoFilter {
    /// Any of these states. Empty means any state.
    pub states: Vec<TodoState>,
    pub context_id: Option<i64>,
    pub project_id: Option<i64>,
    /// Carries this tag.
    pub tag: Option<String>,
    pub starred: Option<bool>,
    pub visibility: Visibility,
    /// Has a due date at or before this.
    pub due_by: Option<Timestamp>,
    /// Completed at or after this.
    pub completed_since: Option<Timestamp>,
    pub order: TodoOrder,
    pub limit: Option<u32>,
    pub offset: u32,
}

impl TodoFilter {
    pub fn in_states(states: &[TodoState]) -> Self {
        Self {
            states: states.to_vec(),
            ..Self::default()
        }
    }

    /// Next actions: active and not hidden. The Rails `active` scope.
    pub fn next_actions() -> Self {
        Self {
            states: vec![TodoState::Active],
            visibility: Visibility::VisibleOnly,
            ..Self::default()
        }
    }

    pub fn completed() -> Self {
        Self {
            states: vec![TodoState::Completed],
            order: TodoOrder::CompletedNewestFirst,
            ..Self::default()
        }
    }

    pub fn context(mut self, id: i64) -> Self {
        self.context_id = Some(id);
        self
    }

    pub fn project(mut self, id: i64) -> Self {
        self.project_id = Some(id);
        self
    }

    pub fn tagged(mut self, tag: &str) -> Self {
        self.tag = Some(tag.to_owned());
        self
    }

    /// The WHERE clause and its parameters. Used for both listing and counting.
    fn conditions(&self) -> (String, Vec<Value>) {
        let mut clauses: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        if !self.states.is_empty() {
            let marks = vec!["?"; self.states.len()].join(", ");
            clauses.push(format!("todos.state IN ({marks})"));
            params.extend(
                self.states
                    .iter()
                    .map(|s| Value::from(s.as_str().to_owned())),
            );
        }
        if let Some(id) = self.context_id {
            clauses.push("todos.context_id = ?".into());
            params.push(id.into());
        }
        if let Some(id) = self.project_id {
            clauses.push("todos.project_id = ?".into());
            params.push(id.into());
        }
        if let Some(tag) = &self.tag {
            clauses.push(
                "EXISTS (SELECT 1 FROM todo_tags link JOIN tags ON tags.id = link.tag_id
                          WHERE link.todo_id = todos.id AND tags.name = ?)"
                    .into(),
            );
            params.push(normalize_tag_name(tag).into());
        }
        if let Some(starred) = self.starred {
            clauses.push("todos.starred = ?".into());
            params.push(starred.into());
        }
        const HIDDEN: &str =
            "(contexts.state = 'hidden' OR coalesce(projects.state = 'hidden', 0))";
        match self.visibility {
            Visibility::Any => {}
            Visibility::VisibleOnly => clauses.push(format!("NOT {HIDDEN}")),
            Visibility::HiddenOnly => clauses.push(HIDDEN.into()),
        }
        if let Some(due_by) = self.due_by {
            clauses.push("todos.due <= ?".into());
            params.push(time::to_db(due_by).into());
        }
        if let Some(since) = self.completed_since {
            clauses.push("todos.completed_at >= ?".into());
            params.push(time::to_db(since).into());
        }
        let sql = if clauses.is_empty() {
            "1".to_owned()
        } else {
            clauses.join(" AND ")
        };
        (sql, params)
    }
}

const TODO_JOINS: &str = "FROM todos
     JOIN contexts ON contexts.id = todos.context_id
     LEFT JOIN projects ON projects.id = todos.project_id";

pub(crate) fn find_todos(conn: &Connection, filter: &TodoFilter) -> Result<Vec<Todo>> {
    let (conditions, mut params) = filter.conditions();
    let order = match filter.order {
        TodoOrder::DueThenAge => "todos.due IS NULL, todos.due, todos.created_at, todos.id",
        TodoOrder::CompletedNewestFirst => "todos.completed_at DESC, todos.id DESC",
        TodoOrder::ShowFrom => {
            "todos.show_from IS NULL, todos.show_from, todos.created_at, todos.id"
        }
    };
    // LIMIT -1 means no limit in SQLite.
    params.push(filter.limit.map_or(-1, i64::from).into());
    params.push(i64::from(filter.offset).into());
    let sql = format!(
        "SELECT {TODO_COLUMNS} {TODO_JOINS} WHERE {conditions} ORDER BY {order} LIMIT ? OFFSET ?"
    );
    query_todos(conn, &sql, params_from_iter(params))
}

/// Completed todos in the three "done" buckets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DoneView {
    pub today: Vec<Todo>,
    pub rest_of_week: Vec<Todo>,
    pub rest_of_month: Vec<Todo>,
}

impl DoneView {
    pub fn len(&self) -> usize {
        self.today.len() + self.rest_of_week.len() + self.rest_of_month.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One page of a longer list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub todos: Vec<Todo>,
    /// How many todos match in all.
    pub total: u32,
}

/// Open todos with a due date, by how soon they are due.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarView {
    /// Due now or overdue.
    pub due_today: Vec<Todo>,
    pub due_this_week: Vec<Todo>,
    pub due_next_week: Vec<Todo>,
    pub due_this_month: Vec<Todo>,
    pub due_after_this_month: Vec<Todo>,
}

/// Projects sorted for the review screen. A project can be in more than one
/// of the first three lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewView {
    pub needs_review: Vec<Project>,
    pub stalled: Vec<Project>,
    pub blocked: Vec<Project>,
    /// Uncompleted projects not due for review, least recently reviewed first.
    pub current: Vec<Project>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchResults {
    pub open_todos: Vec<Todo>,
    pub completed_todos: Vec<Todo>,
    pub projects: Vec<Project>,
    pub notes: Vec<Note>,
    pub contexts: Vec<Context>,
    pub tags: Vec<String>,
}

impl SearchResults {
    pub fn number_of_finds(&self) -> usize {
        self.open_todos.len()
            + self.completed_todos.len()
            + self.projects.len()
            + self.notes.len()
            + self.contexts.len()
            + self.tags.len()
    }
}

/// A LIKE pattern matching `terms` anywhere, with LIKE's own wildcards escaped
/// so they are searched for literally. Use with `ESCAPE '\'`.
fn like_pattern(terms: &str) -> String {
    let mut pattern = String::with_capacity(terms.len() + 2);
    pattern.push('%');
    for c in terms.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

impl Store {
    /// Every context, in display order.
    pub fn contexts(&self) -> Result<Vec<Context>> {
        let sql = format!("SELECT {CONTEXT_COLUMNS} FROM contexts ORDER BY position, id");
        let mut stmt = self.conn.prepare(&sql)?;
        let raw = stmt
            .query_map([], RawContext::read)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raw.into_iter().map(RawContext::into_context).collect()
    }

    /// Todos matching a filter.
    pub fn find_todos(&self, filter: &TodoFilter) -> Result<Vec<Todo>> {
        find_todos(&self.conn, filter)
    }

    /// How many todos match a filter, ignoring its limit and offset.
    pub fn count_todos(&self, filter: &TodoFilter) -> Result<u32> {
        let (conditions, params) = filter.conditions();
        let sql = format!("SELECT count(*) {TODO_JOINS} WHERE {conditions}");
        Ok(self
            .conn
            .query_row(&sql, params_from_iter(params), |row| row.get(0))?)
    }

    /// The home view: each active context with its next actions. Contexts with
    /// nothing to show are omitted.
    pub fn home(&self) -> Result<Vec<ContextTodos>> {
        let mut groups = Vec::new();
        for context in self.contexts()? {
            if context.state != ContextState::Active {
                continue;
            }
            let todos = self.find_todos(&TodoFilter::next_actions().context(context.id))?;
            if !todos.is_empty() {
                groups.push(ContextTodos { context, todos });
            }
        }
        Ok(groups)
    }

    /// The tickler: deferred todos by the date they return, then pending ones.
    pub fn tickler(&self) -> Result<Vec<Todo>> {
        let sql = format!(
            "SELECT {TODO_COLUMNS} FROM todos
              WHERE todos.state IN ('deferred', 'pending')
              ORDER BY todos.state = 'pending', todos.show_from, todos.created_at, todos.id"
        );
        query_todos(&self.conn, &sql, [])
    }

    /// Uncompleted todos hidden by their context or project.
    pub fn hidden_todos(&self) -> Result<Vec<Todo>> {
        self.find_todos(&TodoFilter {
            states: vec![TodoState::Active, TodoState::Deferred, TodoState::Pending],
            visibility: Visibility::HiddenOnly,
            ..TodoFilter::default()
        })
    }

    /// Completed todos from today, earlier this week and earlier this month.
    /// `scope` narrows to a context, project or tag; its state, order and
    /// paging settings are ignored.
    pub fn done(&self, scope: &TodoFilter, now: Timestamp) -> Result<DoneView> {
        let prefs = load_preferences(&self.conn)?;
        let bounds = DoneBounds::at(now, &load_clock(&self.conn)?, prefs.week_starts);
        // Early in a month the week can have started in the previous one.
        let since = bounds.start_of_week.min(bounds.start_of_month);
        let completed = self.find_todos(&TodoFilter {
            completed_since: Some(since),
            limit: None,
            offset: 0,
            context_id: scope.context_id,
            project_id: scope.project_id,
            tag: scope.tag.clone(),
            ..TodoFilter::completed()
        })?;

        let mut view = DoneView::default();
        for todo in completed {
            match bounds.period(todo.completed_at) {
                Some(DonePeriod::Today) => view.today.push(todo),
                Some(DonePeriod::RestOfWeek) => view.rest_of_week.push(todo),
                Some(DonePeriod::RestOfMonth) => view.rest_of_month.push(todo),
                None => {}
            }
        }
        Ok(view)
    }

    /// Every completed todo, newest first, a page at a time. Pages are numbered
    /// from 1. `scope` narrows as for [`Store::done`].
    pub fn all_done(&self, scope: &TodoFilter, page: u32, per_page: u32) -> Result<Page> {
        let filter = TodoFilter {
            context_id: scope.context_id,
            project_id: scope.project_id,
            tag: scope.tag.clone(),
            limit: Some(per_page),
            offset: page.saturating_sub(1) * per_page,
            ..TodoFilter::completed()
        };
        Ok(Page {
            total: self.count_todos(&filter)?,
            todos: self.find_todos(&filter)?,
        })
    }

    /// Open todos that have a due date, grouped by how soon they are due.
    pub fn calendar(&self, now: Timestamp) -> Result<CalendarView> {
        let prefs = load_preferences(&self.conn)?;
        let bounds = CalendarBounds::at(now, &load_clock(&self.conn)?, prefs.week_starts);
        let sql = format!(
            "SELECT {TODO_COLUMNS} FROM todos
              WHERE todos.state <> 'completed' AND todos.due IS NOT NULL
              ORDER BY todos.due, todos.id"
        );
        let mut view = CalendarView::default();
        for todo in query_todos(&self.conn, &sql, [])? {
            let due = todo
                .due
                .expect("the query selects only todos with a due date");
            match bounds.period(due) {
                DuePeriod::Today => view.due_today.push(todo),
                DuePeriod::ThisWeek => view.due_this_week.push(todo),
                DuePeriod::NextWeek => view.due_next_week.push(todo),
                DuePeriod::ThisMonth => view.due_this_month.push(todo),
                DuePeriod::AfterThisMonth => view.due_after_this_month.push(todo),
            }
        }
        Ok(view)
    }

    /// Projects sorted into the review screen's lists.
    pub fn review(&self, now: Timestamp) -> Result<ReviewView> {
        let prefs = load_preferences(&self.conn)?;
        let clock = load_clock(&self.conn)?;
        let mut view = ReviewView::default();
        for project in self.projects()? {
            let counts = todo_counts(&self.conn, project.id)?;
            let needs_review = project.needs_review(now, prefs.review_period, &clock);
            if is_stalled(project.state, counts) {
                view.stalled.push(project.clone());
            }
            if is_blocked(project.state, counts) {
                view.blocked.push(project.clone());
            }
            if needs_review {
                view.needs_review.push(project);
            } else if project.state != ProjectState::Completed {
                view.current.push(project);
            }
        }
        view.current.sort_by_key(|project| project.last_reviewed);
        Ok(view)
    }

    /// Find `terms` as a substring of todo descriptions and notes, project
    /// names and descriptions, note bodies, context names and tag names.
    ///
    /// Matching ignores case for ASCII letters only, which is what SQLite's
    /// LIKE does.
    pub fn search(&self, terms: &str) -> Result<SearchResults> {
        let pattern = like_pattern(terms);
        let todos = |condition: &str, order: &str| {
            let sql = format!(
                "SELECT {TODO_COLUMNS} FROM todos
                  WHERE (todos.description LIKE ?1 ESCAPE '\\' OR todos.notes LIKE ?1 ESCAPE '\\')
                    AND {condition}
                  ORDER BY {order}"
            );
            query_todos(&self.conn, &sql, [&pattern])
        };

        let project_sql = format!(
            "SELECT {PROJECT_COLUMNS} FROM projects
              WHERE name LIKE ?1 ESCAPE '\\' OR description LIKE ?1 ESCAPE '\\'
              ORDER BY name"
        );
        let mut stmt = self.conn.prepare(&project_sql)?;
        let projects = stmt
            .query_map([&pattern], RawProject::read)?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(RawProject::into_project)
            .collect::<Result<_>>()?;

        let context_sql = format!(
            "SELECT {CONTEXT_COLUMNS} FROM contexts WHERE name LIKE ?1 ESCAPE '\\' ORDER BY position"
        );
        let mut stmt = self.conn.prepare(&context_sql)?;
        let contexts = stmt
            .query_map([&pattern], RawContext::read)?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(RawContext::into_context)
            .collect::<Result<_>>()?;

        let mut stmt = self
            .conn
            .prepare("SELECT name FROM tags WHERE name LIKE ?1 ESCAPE '\\' ORDER BY name")?;
        let tags = stmt
            .query_map([&pattern], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;

        Ok(SearchResults {
            open_todos: todos(
                "todos.completed_at IS NULL",
                "todos.due IS NULL, todos.due, todos.created_at, todos.id",
            )?,
            completed_todos: todos(
                "todos.completed_at IS NOT NULL",
                "todos.completed_at DESC, todos.id DESC",
            )?,
            projects,
            notes: query_notes(
                &self.conn,
                "WHERE body LIKE ?1 ESCAPE '\\' ORDER BY created_at DESC, id DESC",
                [&pattern],
            )?,
            contexts,
            tags,
        })
    }
}
