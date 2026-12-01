//! What each screen shows, loaded from the store into plain values. Nothing
//! here touches the UI toolkit, so the screens' content is tested directly.

use std::collections::HashMap;

use jiff::Timestamp;
use jiff::civil::Date;
use tracks_core::staleness::{StaleLevel, days_stale, stale_level};
use tracks_core::{Context, ContextState, Project, ProjectState, Todo, TodoState, UserClock};
use tracks_store::{DueStyle, Preferences, Result, Store, TodoFilter, TodoOrder, Visibility};

use crate::i18n::{self, t, tf};

const OPEN_STATES: [TodoState; 3] = [TodoState::Active, TodoState::Deferred, TodoState::Pending];
const WAITING_STATES: [TodoState; 2] = [TodoState::Deferred, TodoState::Pending];

/// A coloured label on a todo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    pub class: &'static str,
    pub text: String,
}

/// One todo, with everything its row displays already worked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoRow {
    pub id: i64,
    pub description: String,
    pub notes: Option<String>,
    pub state: TodoState,
    pub starred: bool,
    pub context_id: i64,
    pub context_name: String,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub tags: Vec<String>,
    pub due: Option<Date>,
    pub show_from: Option<Date>,
    /// Due, deferred-until, waiting or completed label.
    pub badges: Vec<Badge>,
    /// CSS class for how long an undated todo has sat untouched.
    pub stale: &'static str,
    /// Uncompleted todos this one waits on.
    pub waiting_on: Vec<(i64, String)>,
    pub recurring: bool,
}

impl TodoRow {
    pub fn is_completed(&self) -> bool {
        self.state == TodoState::Completed
    }
}

/// How far away a due date is, worded and coloured as in the Rails app.
///
/// Within the coming week the label counts days or names the weekday,
/// according to `style`. Further out it shows the date.
pub fn due_badge(due: Date, today: Date, formatted: &str, style: DueStyle) -> Badge {
    let days = today
        .until(due)
        .map_or(0, |span| i64::from(span.get_days()));
    let count = days.abs().to_string();
    let (class, text) = match days {
        i64::MIN..=-2 => ("overdue", tf("due.overdue_many", &[("days", &count)])),
        -1 => ("overdue", tf("due.overdue_one", &[("days", &count)])),
        0 => ("due-today", t("due.today").to_owned()),
        1 => ("due-soon", t("due.tomorrow").to_owned()),
        2..=7 => (
            "due-week",
            match style {
                DueStyle::InDays => tf("due.in_days", &[("days", &count)]),
                DueStyle::OnWeekday => {
                    let weekday = i18n::format_date("%A", due).unwrap_or_default();
                    tf("due.on", &[("date", &weekday)])
                }
            },
        ),
        _ => ("due-later", tf("due.date", &[("date", formatted)])),
    };
    Badge { class, text }
}

/// Today's date as the window heading shows it.
pub fn title_date(store: &Store, now: Timestamp) -> Result<String> {
    let today = store.clock()?.date(now);
    let format = store.preferences()?.title_date_format;
    Ok(i18n::format_date(&format, today).unwrap_or_else(|_| today.to_string()))
}

/// Names, preferences and the clock, loaded once per screen.
pub struct Lookup {
    pub now: Timestamp,
    pub today: Date,
    pub clock: UserClock,
    pub prefs: Preferences,
    contexts: HashMap<i64, Context>,
    projects: HashMap<i64, Project>,
}

impl Lookup {
    pub fn load(store: &Store, now: Timestamp) -> Result<Self> {
        let clock = store.clock()?;
        Ok(Self {
            now,
            today: clock.date(now),
            clock,
            prefs: store.preferences()?,
            contexts: store.contexts()?.into_iter().map(|c| (c.id, c)).collect(),
            projects: store.projects()?.into_iter().map(|p| (p.id, p)).collect(),
        })
    }

    /// A date in the user's date format preference.
    pub fn format_date(&self, date: Date) -> String {
        i18n::format_date(&self.prefs.date_format, date).unwrap_or_else(|_| date.to_string())
    }

    pub fn row(&self, store: &Store, todo: &Todo) -> Result<TodoRow> {
        let local = |at: Option<Timestamp>| at.map(|at| self.clock.date(at));
        let (due, show_from) = (local(todo.due), local(todo.show_from));

        let mut waiting_on = Vec::new();
        if todo.state == TodoState::Pending {
            for id in store.predecessor_ids(todo.id)? {
                let predecessor = store.todo(id)?;
                if !predecessor.is_completed() {
                    waiting_on.push((id, predecessor.description));
                }
            }
        }

        let mut badges = Vec::new();
        match todo.state {
            TodoState::Completed => {
                if let Some(day) = local(todo.completed_at) {
                    let text = format!("Done {}", self.format_date(day));
                    badges.push(Badge {
                        class: "done",
                        text,
                    });
                }
            }
            _ => {
                if let Some(day) = due {
                    badges.push(due_badge(
                        day,
                        self.today,
                        &self.format_date(day),
                        self.prefs.due_style,
                    ));
                }
                if let Some(day) = show_from.filter(|_| todo.state != TodoState::Active) {
                    let text = format!("Shows {}", self.format_date(day));
                    badges.push(Badge {
                        class: "deferred",
                        text,
                    });
                }
                if todo.state == TodoState::Pending {
                    badges.push(Badge {
                        class: "pending",
                        text: "Waiting".to_owned(),
                    });
                }
            }
        }

        let stale = match todo.state {
            TodoState::Active => {
                match stale_level(days_stale(todo, self.now), self.prefs.staleness_starts) {
                    StaleLevel::Fresh => "",
                    StaleLevel::Stale1 => "stale1",
                    StaleLevel::Stale2 => "stale2",
                    StaleLevel::Stale3 => "stale3",
                }
            }
            _ => "",
        };

        Ok(TodoRow {
            id: todo.id,
            description: todo.description.clone(),
            notes: todo.notes.clone(),
            state: todo.state,
            starred: todo.starred,
            context_id: todo.context_id,
            context_name: self
                .contexts
                .get(&todo.context_id)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            project_id: todo.project_id,
            project_name: todo
                .project_id
                .and_then(|id| self.projects.get(&id))
                .map(|p| p.name.clone()),
            tags: store.todo_tags(todo.id)?,
            due,
            show_from,
            badges,
            stale,
            waiting_on,
            recurring: todo.recurring_todo_id.is_some(),
        })
    }

    pub fn rows(&self, store: &Store, todos: &[Todo]) -> Result<Vec<TodoRow>> {
        todos.iter().map(|todo| self.row(store, todo)).collect()
    }
}

/// The sidebar lists, already filtered by the sidebar preferences.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sidebar {
    pub contexts: Vec<Context>,
    pub hidden_contexts: Vec<Context>,
    pub projects: Vec<Project>,
    pub hidden_projects: Vec<Project>,
    pub completed_projects: Vec<Project>,
    pub tags: Vec<String>,
}

pub fn sidebar(store: &Store) -> Result<Sidebar> {
    let prefs = store.preferences()?;
    let mut side = Sidebar {
        tags: store.tags()?,
        ..Sidebar::default()
    };
    for context in store.contexts()? {
        match context.state {
            ContextState::Active => side.contexts.push(context),
            ContextState::Hidden if prefs.show_hidden_contexts_in_sidebar => {
                side.hidden_contexts.push(context);
            }
            _ => {}
        }
    }
    for project in store.projects()? {
        match project.state {
            ProjectState::Active => side.projects.push(project),
            ProjectState::Hidden if prefs.show_hidden_projects_in_sidebar => {
                side.hidden_projects.push(project);
            }
            ProjectState::Completed if prefs.show_completed_projects_in_sidebar => {
                side.completed_projects.push(project);
            }
            _ => {}
        }
    }
    Ok(side)
}

/// Names offered by the context and project fields.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choices {
    pub contexts: Vec<String>,
    pub projects: Vec<String>,
}

pub fn choices(store: &Store) -> Result<Choices> {
    Ok(Choices {
        contexts: store
            .contexts()?
            .into_iter()
            .filter(|c| c.state != ContextState::Closed)
            .map(|c| c.name)
            .collect(),
        projects: store
            .projects()?
            .into_iter()
            .filter(|p| p.state != ProjectState::Completed)
            .map(|p| p.name)
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextGroup {
    pub id: i64,
    pub name: String,
    pub rows: Vec<TodoRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    pub groups: Vec<ContextGroup>,
    pub completed: Vec<TodoRow>,
    /// Deferred or pending todos, which the tickler shows.
    pub waiting: u32,
    /// Next actions hidden by their context or project.
    pub hidden: u32,
}

fn recently_completed(store: &Store, look: &Lookup, scope: &TodoFilter) -> Result<Vec<TodoRow>> {
    let filter = TodoFilter {
        states: vec![TodoState::Completed],
        order: TodoOrder::CompletedNewestFirst,
        limit: Some(look.prefs.show_number_completed),
        ..scope.clone()
    };
    look.rows(store, &store.find_todos(&filter)?)
}

pub fn home(store: &Store, now: Timestamp) -> Result<Home> {
    let look = Lookup::load(store, now)?;
    let mut groups = Vec::new();
    for group in store.home()? {
        groups.push(ContextGroup {
            id: group.context.id,
            name: group.context.name,
            rows: look.rows(store, &group.todos)?,
        });
    }
    Ok(Home {
        groups,
        completed: recently_completed(store, &look, &TodoFilter::default())?,
        waiting: store.count_todos(&TodoFilter::in_states(&WAITING_STATES))?,
        hidden: store.count_todos(&TodoFilter {
            states: vec![TodoState::Active],
            visibility: Visibility::HiddenOnly,
            ..TodoFilter::default()
        })?,
    })
}

/// The three lists a context, project or tag screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sections {
    pub active: Vec<TodoRow>,
    /// Deferred and pending.
    pub waiting: Vec<TodoRow>,
    pub completed: Vec<TodoRow>,
}

fn sections(store: &Store, look: &Lookup, scope: &TodoFilter) -> Result<Sections> {
    let active = TodoFilter {
        states: vec![TodoState::Active],
        ..scope.clone()
    };
    let waiting = TodoFilter {
        states: WAITING_STATES.to_vec(),
        order: TodoOrder::ShowFrom,
        ..scope.clone()
    };
    Ok(Sections {
        active: look.rows(store, &store.find_todos(&active)?)?,
        waiting: look.rows(store, &store.find_todos(&waiting)?)?,
        completed: recently_completed(store, look, scope)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextScreen {
    pub context: Context,
    pub sections: Sections,
    /// Every todo the context holds; deleting the context deletes them.
    pub total: u32,
}

pub fn context_screen(store: &Store, id: i64, now: Timestamp) -> Result<ContextScreen> {
    let look = Lookup::load(store, now)?;
    let scope = TodoFilter::default().context(id);
    Ok(ContextScreen {
        context: store.context(id)?,
        sections: sections(store, &look, &scope)?,
        total: store.count_todos(&scope)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScreen {
    pub project: Project,
    pub default_context: Option<String>,
    pub sections: Sections,
    pub total: u32,
}

pub fn project_screen(store: &Store, id: i64, now: Timestamp) -> Result<ProjectScreen> {
    let look = Lookup::load(store, now)?;
    let scope = TodoFilter::default().project(id);
    let project = store.project(id)?;
    Ok(ProjectScreen {
        default_context: project
            .default_context_id
            .and_then(|id| look.contexts.get(&id))
            .map(|c| c.name.clone()),
        project,
        sections: sections(store, &look, &scope)?,
        total: store.count_todos(&scope)?,
    })
}

pub fn tag_screen(store: &Store, tag: &str, now: Timestamp) -> Result<Sections> {
    let look = Lookup::load(store, now)?;
    sections(store, &look, &TodoFilter::default().tagged(tag))
}

/// Starred todos that are not done.
pub fn starred(store: &Store, now: Timestamp) -> Result<Vec<TodoRow>> {
    let look = Lookup::load(store, now)?;
    let filter = TodoFilter {
        states: OPEN_STATES.to_vec(),
        starred: Some(true),
        ..TodoFilter::default()
    };
    look.rows(store, &store.find_todos(&filter)?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tickler {
    pub deferred: Vec<TodoRow>,
    pub pending: Vec<TodoRow>,
}

pub fn tickler(store: &Store, now: Timestamp) -> Result<Tickler> {
    let look = Lookup::load(store, now)?;
    let (deferred, pending): (Vec<Todo>, Vec<Todo>) = store
        .tickler()?
        .into_iter()
        .partition(|todo| todo.state == TodoState::Deferred);
    Ok(Tickler {
        deferred: look.rows(store, &deferred)?,
        pending: look.rows(store, &pending)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLine {
    pub project: Project,
    pub active: u32,
    pub waiting: u32,
}

/// Every project with its open todo counts, in display order.
pub fn project_lines(store: &Store) -> Result<Vec<ProjectLine>> {
    let mut lines = Vec::new();
    for project in store.projects()? {
        let scope = TodoFilter::default().project(project.id);
        lines.push(ProjectLine {
            active: store.count_todos(&TodoFilter {
                states: vec![TodoState::Active],
                ..scope.clone()
            })?,
            waiting: store.count_todos(&TodoFilter {
                states: WAITING_STATES.to_vec(),
                ..scope
            })?,
            project,
        });
    }
    Ok(lines)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextLine {
    pub context: Context,
    pub active: u32,
}

pub fn context_lines(store: &Store) -> Result<Vec<ContextLine>> {
    let mut lines = Vec::new();
    for context in store.contexts()? {
        let filter = TodoFilter::in_states(&[TodoState::Active]).context(context.id);
        lines.push(ContextLine {
            active: store.count_todos(&filter)?,
            context,
        });
    }
    Ok(lines)
}

/// Todos that `todo_id` could be made to wait on: every open todo but itself
/// and the ones it already waits on.
pub fn predecessor_candidates(store: &Store, todo_id: i64) -> Result<Vec<(i64, String)>> {
    let already = store.predecessor_ids(todo_id)?;
    let contexts: HashMap<i64, String> = store
        .contexts()?
        .into_iter()
        .map(|c| (c.id, c.name))
        .collect();
    let mut candidates: Vec<(i64, String)> = store
        .find_todos(&TodoFilter::in_states(&OPEN_STATES))?
        .into_iter()
        .filter(|todo| todo.id != todo_id && !already.contains(&todo.id))
        .map(|todo| {
            let context = contexts.get(&todo.context_id).map_or("", String::as_str);
            (todo.id, format!("{} [{context}]", todo.description))
        })
        .collect();
    candidates.sort_by_key(|(_, label)| label.to_lowercase());
    Ok(candidates)
}

// ---- done, calendar, review -------------------------------------------------

pub const DONE_PER_PAGE: u32 = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub today: Vec<TodoRow>,
    pub rest_of_week: Vec<TodoRow>,
    pub rest_of_month: Vec<TodoRow>,
    /// One page of everything ever completed, newest first.
    pub all: Vec<TodoRow>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}

pub fn done(store: &Store, page: u32, now: Timestamp) -> Result<Done> {
    let look = Lookup::load(store, now)?;
    let recent = store.done(&TodoFilter::default(), now)?;
    let pages = |total: u32| total.div_ceil(DONE_PER_PAGE).max(1);
    let total = store.count_todos(&TodoFilter::completed())?;
    let page = page.clamp(1, pages(total));
    let all = store.all_done(&TodoFilter::default(), page, DONE_PER_PAGE)?;
    Ok(Done {
        today: look.rows(store, &recent.today)?,
        rest_of_week: look.rows(store, &recent.rest_of_week)?,
        rest_of_month: look.rows(store, &recent.rest_of_month)?,
        all: look.rows(store, &all.todos)?,
        total: all.total,
        page,
        pages: pages(all.total),
    })
}

/// Open todos with a due date, in sections by how soon they are due.
pub fn calendar(store: &Store, now: Timestamp) -> Result<Vec<(&'static str, Vec<TodoRow>)>> {
    let look = Lookup::load(store, now)?;
    let view = store.calendar(now)?;
    Ok(vec![
        ("Due today or overdue", look.rows(store, &view.due_today)?),
        (
            "Due later this week",
            look.rows(store, &view.due_this_week)?,
        ),
        ("Due next week", look.rows(store, &view.due_next_week)?),
        (
            "Due later this month",
            look.rows(store, &view.due_this_month)?,
        ),
        (
            "Due after this month",
            look.rows(store, &view.due_after_this_month)?,
        ),
    ])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLine {
    pub project: Project,
    pub active: u32,
    pub waiting: u32,
    /// "Reviewed 12 days ago", or "Never reviewed".
    pub reviewed: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub sections: Vec<(&'static str, &'static str, Vec<ReviewLine>)>,
    pub review_period: u32,
}

pub fn review(store: &Store, now: Timestamp) -> Result<Review> {
    let look = Lookup::load(store, now)?;
    let view = store.review(now)?;
    let lines = |projects: Vec<Project>| -> Result<Vec<ReviewLine>> {
        let mut lines = Vec::new();
        for project in projects {
            let scope = TodoFilter::default().project(project.id);
            let count = |states: &[TodoState]| {
                store.count_todos(&TodoFilter {
                    states: states.to_vec(),
                    ..scope.clone()
                })
            };
            let reviewed = match project.last_reviewed {
                None => "Never reviewed".to_owned(),
                Some(at) => {
                    let days = look
                        .clock
                        .date(at)
                        .until(look.today)
                        .map_or(0, |s| s.get_days());
                    match days {
                        0 => "Reviewed today".to_owned(),
                        1 => "Reviewed yesterday".to_owned(),
                        n => format!("Reviewed {n} days ago"),
                    }
                }
            };
            lines.push(ReviewLine {
                active: count(&[TodoState::Active])?,
                waiting: count(&WAITING_STATES)?,
                reviewed,
                project,
            });
        }
        Ok(lines)
    };
    Ok(Review {
        sections: vec![
            (
                "Due for review",
                "Not reviewed within the review period.",
                lines(view.needs_review)?,
            ),
            (
                "Stalled",
                "Active, with nothing to do and nothing waiting.",
                lines(view.stalled)?,
            ),
            (
                "Blocked",
                "Only deferred or waiting todos, no next action.",
                lines(view.blocked)?,
            ),
            ("Up to date", "Reviewed recently.", lines(view.current)?),
        ],
        review_period: look.prefs.review_period,
    })
}

// ---- notes, recurring, search -----------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub body: String,
    /// The body rendered from Markdown and sanitized.
    pub html: String,
    pub updated: String,
}

fn note_rows(look: &Lookup, notes: Vec<tracks_core::Note>) -> Vec<NoteRow> {
    notes
        .into_iter()
        .map(|note| NoteRow {
            id: note.id,
            project_id: note.project_id,
            project_name: look
                .projects
                .get(&note.project_id)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
            html: crate::markdown::render(&note.body),
            body: note.body,
            updated: look.format_date(look.clock.date(note.updated_at)),
        })
        .collect()
}

/// The notes of one project, or every note.
pub fn notes(store: &Store, project_id: Option<i64>, now: Timestamp) -> Result<Vec<NoteRow>> {
    let look = Lookup::load(store, now)?;
    let notes = match project_id {
        Some(id) => store.project_notes(id)?,
        None => store.notes()?,
    };
    Ok(note_rows(&look, notes))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesRow {
    pub id: i64,
    pub description: String,
    /// The recurrence in words.
    pub pattern: String,
    pub active: bool,
    pub context_name: String,
    pub project_name: Option<String>,
    pub tags: Vec<String>,
    pub generated: u32,
}

pub fn recurring(store: &Store, now: Timestamp) -> Result<Vec<SeriesRow>> {
    let look = Lookup::load(store, now)?;
    let mut rows = Vec::new();
    for series in store.recurring_todos()? {
        rows.push(SeriesRow {
            id: series.id,
            pattern: crate::recurring_form::describe(&series.recurrence, |d| look.format_date(d)),
            active: series.state == tracks_core::RecurringState::Active,
            context_name: look
                .contexts
                .get(&series.context_id)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            project_name: series
                .project_id
                .and_then(|id| look.projects.get(&id))
                .map(|p| p.name.clone()),
            tags: store.recurring_todo_tags(series.id)?,
            generated: series.occurrences_count,
            description: series.description,
        });
    }
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub total: usize,
    pub open: Vec<TodoRow>,
    pub completed: Vec<TodoRow>,
    pub projects: Vec<Project>,
    pub notes: Vec<NoteRow>,
    pub contexts: Vec<Context>,
    pub tags: Vec<String>,
}

pub fn search(store: &Store, terms: &str, now: Timestamp) -> Result<Search> {
    let look = Lookup::load(store, now)?;
    let found = store.search(terms)?;
    Ok(Search {
        total: found.number_of_finds(),
        open: look.rows(store, &found.open_todos)?,
        completed: look.rows(store, &found.completed_todos)?,
        projects: found.projects,
        notes: note_rows(&look, found.notes),
        contexts: found.contexts,
        tags: found.tags,
    })
}

// ---- statistics -------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ChartSeries {
    pub name: String,
    pub values: Vec<f64>,
}

/// One chart: its data, oldest or smallest first, and the words around it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    /// Stable name, used to tell charts apart in the page.
    pub id: &'static str,
    pub title: String,
    /// A sentence of summary figures shown under the title.
    pub note: String,
    /// What the horizontal axis counts.
    pub x_title: &'static str,
    pub labels: Vec<String>,
    pub series: Vec<ChartSeries>,
    /// Draw a line instead of bars: for a level followed over time.
    pub line: bool,
    /// An extra column for the table view and the hover text.
    pub extra: Option<(String, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranking {
    pub title: String,
    pub unit: &'static str,
    pub items: Vec<(String, i64)>,
}

/// A tag in a cloud: its name, how many todos carry it, and its size 0 to 9.
pub type CloudTag = (String, u32, u32);

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    /// Headline figures: a label and its value.
    pub facts: Vec<(String, String)>,
    pub charts: Vec<Chart>,
    pub rankings: Vec<Ranking>,
    /// Tag clouds, each with a title.
    pub tag_clouds: Vec<(String, Vec<CloudTag>)>,
}

fn floats(values: &[u32]) -> Vec<f64> {
    values.iter().map(|v| f64::from(*v)).collect()
}

fn reversed(values: &[u32]) -> Vec<f64> {
    values.iter().rev().map(|v| f64::from(*v)).collect()
}

fn created_completed(created: Vec<f64>, completed: Vec<f64>) -> Vec<ChartSeries> {
    vec![
        ChartSeries {
            name: "Created".into(),
            values: created,
        },
        ChartSeries {
            name: "Completed".into(),
            values: completed,
        },
    ]
}

pub fn stats(store: &Store, now: Timestamp) -> Result<Stats> {
    use jiff::ToSpan;
    use tracks_store::{Period, Running};

    let look = Lookup::load(store, now)?;
    let totals = store.totals()?;
    let recent = store.recent_counts(now)?;
    let ttc = store.time_to_complete()?;
    let fact = |label: &str, value: String| (label.to_owned(), value);
    let mut facts = vec![
        fact("Todos", totals.all_actions.to_string()),
        fact("Completed", totals.completed_actions.to_string()),
        fact("Open", totals.incomplete_actions.to_string()),
        fact("Deferred", totals.deferred_actions.to_string()),
        fact("Waiting", totals.blocked_actions.to_string()),
        fact(
            "Projects",
            format!("{} ({} active)", totals.projects, totals.active_projects),
        ),
        fact(
            "Contexts",
            format!("{} ({} visible)", totals.contexts, totals.visible_contexts),
        ),
        fact("Tags in use", totals.unique_tags.to_string()),
        fact(
            "Created, last 30 days",
            recent.created_last_30_days.to_string(),
        ),
        fact(
            "Completed, last 30 days",
            recent.done_last_30_days.to_string(),
        ),
        fact(
            "Created, last 12 months",
            recent.created_last_12_months.to_string(),
        ),
        fact(
            "Completed, last 12 months",
            recent.done_last_12_months.to_string(),
        ),
    ];
    if totals.completed_actions > 0 {
        facts.push(fact("Average days to complete", format!("{:.1}", ttc.avg)));
        facts.push(fact("Longest days to complete", format!("{:.1}", ttc.max)));
        facts.push(fact("Shortest time to complete", ttc.min_text()));
    }
    if let Some(first) = totals.first_action_at {
        facts.push(fact("First todo", look.format_date(look.clock.date(first))));
    }

    let mut charts = Vec::new();

    let monthly = store.monthly_activity(now)?;
    let month_labels: Vec<String> = (0..monthly.created.len() as i64)
        .rev()
        .map(|back| {
            let month = look.today.first_of_month().saturating_sub(back.months());
            month.strftime("%b %y").to_string()
        })
        .collect();
    charts.push(Chart {
        id: "monthly",
        title: "Todos per month, last 12 months".into(),
        note: format!(
            "On average {:.1} created and {:.1} completed a month. At this month's pace: {:.0} created, {:.0} completed.",
            monthly.avg_created_per_month,
            monthly.avg_completed_per_month,
            monthly.projected_created_this_month,
            monthly.projected_completed_this_month
        ),
        x_title: "Month",
        labels: month_labels,
        series: created_completed(reversed(&monthly.created), reversed(&monthly.completed)),
        line: false,
        extra: None,
    });

    let daily = store.daily_activity(now)?;
    let day_labels: Vec<String> = (0..daily.created.len() as i64)
        .rev()
        .map(|back| {
            look.today
                .saturating_sub(back.days())
                .strftime("%-d %b")
                .to_string()
        })
        .collect();
    charts.push(Chart {
        id: "daily",
        title: "Todos per day, last 30 days".into(),
        note: format!(
            "On average {:.1} created and {:.1} completed a day.",
            daily.avg_created_per_day, daily.avg_completed_per_day
        ),
        x_title: "Day",
        labels: day_labels,
        series: created_completed(reversed(&daily.created), reversed(&daily.completed)),
        line: false,
        extra: None,
    });

    let weeks = |id, title: &str, note: &str, hist: tracks_core::stats::WeekHistogram| Chart {
        id,
        title: title.into(),
        note: note.into(),
        x_title: "Weeks",
        labels: (0..hist.counts.len())
            .map(|week| week.to_string())
            .collect(),
        series: vec![ChartSeries {
            name: "Todos".into(),
            values: floats(&hist.counts),
        }],
        line: false,
        extra: Some((
            "Cumulative".into(),
            hist.cumulative_percent
                .iter()
                .map(|p| format!("{p:.0}%"))
                .collect(),
        )),
    };
    const LAST_BAR: &str = "Bar 0 is under a week. The last bar includes anything longer.";
    charts.push(weeks(
        "completion-time",
        "How long completed todos took",
        LAST_BAR,
        store.completion_time(now)?,
    ));
    charts.push(weeks(
        "running-all",
        "How long open todos have been open",
        &format!("{LAST_BAR} Select a bar to list its todos."),
        store.running_time(Running::All, now)?,
    ));
    charts.push(weeks(
        "running-visible",
        "How long next actions have been open",
        &format!("{LAST_BAR} Select a bar to list its todos."),
        store.running_time(Running::Visible, now)?,
    ));

    let open = store.open_per_week(now)?;
    charts.push(Chart {
        id: "open-per-week",
        title: "Open todos per week, last 52 weeks".into(),
        note: "Counts todos created in the last 53 weeks.".into(),
        x_title: "Weeks ago",
        labels: (0..open.len()).rev().map(|week| week.to_string()).collect(),
        series: vec![ChartSeries {
            name: "Open todos".into(),
            values: reversed(&open),
        }],
        line: true,
        extra: None,
    });

    let weekday_labels: Vec<String> = i18n::weekday_names()
        .iter()
        .map(|day| day[..3].to_owned())
        .collect();
    let hour_labels: Vec<String> = (0..24).map(|hour| format!("{hour:02}")).collect();
    for (id, title, period) in [
        (
            "weekday-all",
            "By day of the week, all time",
            Period::AllTime,
        ),
        (
            "weekday-month",
            "By day of the week, last month",
            Period::LastMonth,
        ),
    ] {
        let counts = store.by_day_of_week(period, now)?;
        charts.push(Chart {
            id,
            title: title.into(),
            note: String::new(),
            x_title: "Day",
            labels: weekday_labels.clone(),
            series: created_completed(floats(&counts.created), floats(&counts.completed)),
            line: false,
            extra: None,
        });
    }
    for (id, title, period) in [
        ("hour-all", "By hour of the day, all time", Period::AllTime),
        (
            "hour-month",
            "By hour of the day, last month",
            Period::LastMonth,
        ),
    ] {
        let counts = store.by_hour_of_day(period, now)?;
        charts.push(Chart {
            id,
            title: title.into(),
            note: String::new(),
            x_title: "Hour",
            labels: hour_labels.clone(),
            series: created_completed(floats(&counts.created), floats(&counts.completed)),
            line: false,
            extra: None,
        });
    }

    let month_ago = tracks_core::stats::days_ago_start_of_day(now, 30, &look.clock);
    let quarter_ago = tracks_core::stats::days_ago_start_of_day(now, 90, &look.clock);
    let named = |counts: Vec<tracks_store::NamedCount>| -> Vec<(String, i64)> {
        counts
            .into_iter()
            .map(|c| (c.name, i64::from(c.count)))
            .collect()
    };
    let rankings = vec![
        Ranking {
            title: "Contexts with the most todos".into(),
            unit: "todos",
            items: named(store.top_contexts(false, Some(10))?),
        },
        Ranking {
            title: "Contexts with the most open todos".into(),
            unit: "open",
            items: named(store.top_contexts(true, Some(10))?),
        },
        Ranking {
            title: "Projects with the most todos".into(),
            unit: "todos",
            items: named(store.top_projects(None)?),
        },
        Ranking {
            title: "Busiest projects, last 30 days".into(),
            unit: "todos",
            items: named(store.top_projects(Some(month_ago))?),
        },
        Ranking {
            title: "Longest running projects".into(),
            unit: "days",
            items: store
                .longest_running_projects(now)?
                .into_iter()
                .map(|(project, days)| (project.name, days))
                .collect(),
        },
    ];

    let cloud = |cloud: tracks_core::stats::TagCloud| -> Vec<(String, u32, u32)> {
        cloud
            .tags
            .iter()
            .map(|tag| (tag.name.clone(), tag.count, cloud.relative_size(tag.count)))
            .collect()
    };
    Ok(Stats {
        facts,
        charts,
        rankings,
        tag_clouds: vec![
            ("Tags, all time".into(), cloud(store.tag_cloud(None)?)),
            (
                "Tags, last 90 days".into(),
                cloud(store.tag_cloud(Some(quarter_ago))?),
            ),
        ],
    })
}

/// The todos behind one bar of a running-time chart. `last_bar` also takes
/// everything older.
pub fn running_todos(
    store: &Store,
    visible_only: bool,
    week: i64,
    last_bar: bool,
    now: Timestamp,
) -> Result<Vec<TodoRow>> {
    let look = Lookup::load(store, now)?;
    let which = if visible_only {
        tracks_store::Running::Visible
    } else {
        tracks_store::Running::All
    };
    look.rows(
        store,
        &store.todos_running_in_week(which, week, last_bar, now)?,
    )
}
