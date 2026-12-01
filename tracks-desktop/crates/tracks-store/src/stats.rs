//! Statistics queries. The arithmetic is in `tracks_core::stats`; this module
//! selects the rows. Port of `app/models/stats/*` and the chart data methods
//! of `StatsController`.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use rusqlite::{Connection, params};
use tracks_core::stats::{
    ActionTimes, CreatedCompleted, DailyActivity, MonthlyActivity, TagCloud, TagCount,
    TimeToComplete, WeekHistogram, by_day_of_week, by_hour_of_day, days_ago_start_of_day,
    months_ago_start_of_day, open_per_week, weeks_running,
};
use tracks_core::{Project, Todo, UserClock, time};

use crate::prefs::load_clock;
use crate::rows::{TODO_COLUMNS, query_todos, timestamp};
use crate::{Result, Store};

/// Headline counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    /// Tag uses on todos; a tag on three todos counts three times.
    pub tags: u32,
    /// Distinct tags used on todos.
    pub unique_tags: u32,
    pub first_action_at: Option<Timestamp>,
    pub projects: u32,
    pub active_projects: u32,
    pub hidden_projects: u32,
    pub completed_projects: u32,
    pub contexts: u32,
    pub visible_contexts: u32,
    pub hidden_contexts: u32,
    pub all_actions: u32,
    pub completed_actions: u32,
    pub incomplete_actions: u32,
    pub deferred_actions: u32,
    pub blocked_actions: u32,
}

/// Created and completed counts for the recent past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecentCounts {
    pub created_last_30_days: u32,
    pub done_last_30_days: u32,
    pub created_last_12_months: u32,
    pub done_last_12_months: u32,
}

/// A context or project with a number of todos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedCount {
    pub id: i64,
    pub name: String,
    pub count: u32,
}

/// Which todos a breakdown covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    AllTime,
    /// Since midnight one calendar month ago.
    LastMonth,
}

/// Which open todos a running-time chart covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    /// Everything not completed.
    All,
    /// Only next actions: active and not hidden.
    Visible,
}

impl Running {
    fn condition(self) -> &'static str {
        match self {
            Self::All => "todos.state <> 'completed'",
            Self::Visible => {
                "todos.state = 'active' AND contexts.state <> 'hidden'
                 AND (projects.id IS NULL OR projects.state <> 'hidden')"
            }
        }
    }
}

const RUNNING_JOINS: &str = "FROM todos
     JOIN contexts ON contexts.id = todos.context_id
     LEFT JOIN projects ON projects.id = todos.project_id";

/// Creation and completion times of todos matching `condition`.
fn action_times(
    conn: &Connection,
    condition: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<ActionTimes>> {
    let sql = format!("SELECT id, created_at, completed_at FROM todos WHERE {condition}");
    let mut stmt = conn.prepare(&sql)?;
    let raw: Vec<(i64, String, Option<String>)> = stmt
        .query_map(params, |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    raw.into_iter()
        .map(|(id, created, completed)| {
            Ok(ActionTimes {
                created_at: timestamp("todos", "created_at", id, &created)?,
                completed_at: completed
                    .map(|text| timestamp("todos", "completed_at", id, &text))
                    .transpose()?,
            })
        })
        .collect()
}

fn count(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<u32> {
    Ok(conn.query_row(sql, params, |row| row.get(0))?)
}

fn named_counts(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<NamedCount>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map(params, |row| {
            Ok(NamedCount {
                id: row.get(0)?,
                name: row.get(1)?,
                count: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

impl Store {
    pub fn totals(&self) -> Result<Totals> {
        let c = |sql: &str| count(&self.conn, sql, []);
        let first: Option<String> =
            self.conn
                .query_row("SELECT min(created_at) FROM todos", [], |row| row.get(0))?;
        Ok(Totals {
            tags: c("SELECT count(*) FROM todo_tags")?,
            unique_tags: c("SELECT count(DISTINCT tag_id) FROM todo_tags")?,
            first_action_at: first
                .map(|t| timestamp("todos", "created_at", 0, &t))
                .transpose()?,
            projects: c("SELECT count(*) FROM projects")?,
            active_projects: c("SELECT count(*) FROM projects WHERE state = 'active'")?,
            hidden_projects: c("SELECT count(*) FROM projects WHERE state = 'hidden'")?,
            completed_projects: c("SELECT count(*) FROM projects WHERE state = 'completed'")?,
            contexts: c("SELECT count(*) FROM contexts")?,
            visible_contexts: c("SELECT count(*) FROM contexts WHERE state = 'active'")?,
            hidden_contexts: c("SELECT count(*) FROM contexts WHERE state = 'hidden'")?,
            all_actions: c("SELECT count(*) FROM todos")?,
            completed_actions: c("SELECT count(*) FROM todos WHERE state = 'completed'")?,
            incomplete_actions: c("SELECT count(*) FROM todos WHERE state <> 'completed'")?,
            deferred_actions: c("SELECT count(*) FROM todos WHERE state = 'deferred'")?,
            blocked_actions: c("SELECT count(*) FROM todos WHERE state = 'pending'")?,
        })
    }

    pub fn recent_counts(&self, now: Timestamp) -> Result<RecentCounts> {
        let clock = load_clock(&self.conn)?;
        let month = time::to_db(months_ago_start_of_day(now, 1, &clock));
        let year = time::to_db(months_ago_start_of_day(now, 12, &clock));
        let created = "SELECT count(*) FROM todos WHERE created_at > ?1";
        let done = "SELECT count(*) FROM todos WHERE state = 'completed' AND completed_at > ?1";
        Ok(RecentCounts {
            created_last_30_days: count(&self.conn, created, [&month])?,
            done_last_30_days: count(&self.conn, done, [&month])?,
            created_last_12_months: count(&self.conn, created, [&year])?,
            done_last_12_months: count(&self.conn, done, [&year])?,
        })
    }

    /// How long completed todos took.
    pub fn time_to_complete(&self) -> Result<TimeToComplete> {
        Ok(TimeToComplete::of(&action_times(
            &self.conn,
            "state = 'completed'",
            [],
        )?))
    }

    /// Created and completed per month for the last 13 months.
    pub fn monthly_activity(&self, now: Timestamp) -> Result<MonthlyActivity> {
        let clock = load_clock(&self.conn)?;
        // Three months more than charted, for the running average.
        let cut_off = time::to_db(months_ago_start_of_day(now, 15, &clock));
        let actions = action_times(
            &self.conn,
            "created_at > ?1 OR completed_at > ?1",
            [cut_off],
        )?;
        Ok(MonthlyActivity::of(&actions, now, &clock))
    }

    /// Created and completed per day for the last 30 days.
    pub fn daily_activity(&self, now: Timestamp) -> Result<DailyActivity> {
        let clock = load_clock(&self.conn)?;
        let cut_off = time::to_db(days_ago_start_of_day(now, 30, &clock));
        let actions = action_times(
            &self.conn,
            "created_at > ?1 OR completed_at > ?1",
            [cut_off],
        )?;
        Ok(DailyActivity::of(&actions, now, &clock))
    }

    /// Completed todos by the number of weeks they took.
    pub fn completion_time(&self, now: Timestamp) -> Result<WeekHistogram> {
        let actions = action_times(&self.conn, "state = 'completed'", [])?;
        Ok(WeekHistogram::completion_time(&actions, now))
    }

    /// Open todos by the number of weeks since they were created.
    pub fn running_time(&self, which: Running, now: Timestamp) -> Result<WeekHistogram> {
        Ok(WeekHistogram::running_time(
            &self.running_created_at(which)?.1,
            now,
        ))
    }

    fn running_created_at(&self, which: Running) -> Result<(Vec<i64>, Vec<Timestamp>)> {
        let sql = format!(
            "SELECT todos.id, todos.created_at {RUNNING_JOINS} WHERE {} ORDER BY todos.id",
            which.condition()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let raw: Vec<(i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut ids = Vec::with_capacity(raw.len());
        let mut created = Vec::with_capacity(raw.len());
        for (id, text) in raw {
            ids.push(id);
            created.push(timestamp("todos", "created_at", id, &text)?);
        }
        Ok((ids, created))
    }

    /// The todos behind one bar of a running-time chart: those created `week`
    /// weeks ago, or that long ago and longer when `and_beyond` is set (the
    /// chart's last bar).
    pub fn todos_running_in_week(
        &self,
        which: Running,
        week: i64,
        and_beyond: bool,
        now: Timestamp,
    ) -> Result<Vec<Todo>> {
        let (ids, created) = self.running_created_at(which)?;
        let selected: Vec<String> = ids
            .iter()
            .zip(&created)
            .filter(|(_, at)| {
                let weeks = weeks_running(**at, now);
                if and_beyond {
                    weeks >= week
                } else {
                    weeks == week
                }
            })
            .map(|(id, _)| id.to_string())
            .collect();
        if selected.is_empty() {
            return Ok(Vec::new());
        }
        // The ids come from the database, so joining them into the SQL is safe.
        let sql = format!(
            "SELECT {TODO_COLUMNS} FROM todos WHERE todos.id IN ({})
              ORDER BY todos.created_at DESC, todos.id",
            selected.join(", ")
        );
        query_todos(&self.conn, &sql, [])
    }

    /// For each of the last 52 weeks, how many todos were open during it.
    pub fn open_per_week(&self, now: Timestamp) -> Result<Vec<u32>> {
        // Rails measures the 53 weeks back from midnight UTC today.
        let midnight_utc = TimeZone::UTC
            .to_datetime(now)
            .start_of_day()
            .checked_sub((53 * 7).days())
            .expect("a date within range");
        let cut_off = UserClock::utc().instant(midnight_utc);
        let actions = action_times(&self.conn, "created_at > ?1", [time::to_db(cut_off)])?;
        Ok(open_per_week(&actions, now))
    }

    /// Created and completed counts by weekday, Sunday first.
    pub fn by_day_of_week(&self, period: Period, now: Timestamp) -> Result<CreatedCompleted> {
        let clock = load_clock(&self.conn)?;
        let (created, completed) = self.times_in(period, now, &clock)?;
        Ok(by_day_of_week(&created, &completed, &clock))
    }

    /// Created and completed counts by hour of the day.
    pub fn by_hour_of_day(&self, period: Period, now: Timestamp) -> Result<CreatedCompleted> {
        let clock = load_clock(&self.conn)?;
        let (created, completed) = self.times_in(period, now, &clock)?;
        Ok(by_hour_of_day(&created, &completed, &clock))
    }

    /// Creation times and completion times falling in a period. The two lists
    /// are independent: a todo created long ago and completed last week
    /// contributes only its completion to the last month.
    fn times_in(
        &self,
        period: Period,
        now: Timestamp,
        clock: &UserClock,
    ) -> Result<(Vec<Timestamp>, Vec<Timestamp>)> {
        let actions = action_times(&self.conn, "1", [])?;
        let cut_off = match period {
            Period::AllTime => None,
            Period::LastMonth => Some(months_ago_start_of_day(now, 1, clock)),
        };
        let keep = |at: &Timestamp| cut_off.is_none_or(|cut_off| *at > cut_off);
        let created = actions.iter().map(|a| a.created_at).filter(keep).collect();
        let completed = actions
            .iter()
            .filter_map(|a| a.completed_at)
            .filter(keep)
            .collect();
        Ok((created, completed))
    }

    /// Contexts by number of todos, most first. With `running`, only open
    /// todos in contexts that are not hidden.
    pub fn top_contexts(&self, running: bool, limit: Option<u32>) -> Result<Vec<NamedCount>> {
        let condition = if running {
            "AND todos.completed_at IS NULL AND contexts.state <> 'hidden'"
        } else {
            ""
        };
        let sql = format!(
            "SELECT contexts.id, contexts.name, count(*) AS total
               FROM contexts JOIN todos ON todos.context_id = contexts.id
              WHERE 1 {condition}
              GROUP BY contexts.id, contexts.name
              ORDER BY total DESC, contexts.name
              LIMIT ?1"
        );
        named_counts(&self.conn, &sql, [limit.map_or(-1, i64::from)])
    }

    /// The ten projects with the most todos. With `since`, only todos created
    /// or completed after it count.
    pub fn top_projects(&self, since: Option<Timestamp>) -> Result<Vec<NamedCount>> {
        // The earliest representable text sorts before every stored timestamp.
        let cut_off = since.map_or_else(String::new, time::to_db);
        named_counts(
            &self.conn,
            "SELECT projects.id, projects.name, count(*) AS total
               FROM projects JOIN todos ON todos.project_id = projects.id
              WHERE ?1 = '' OR todos.created_at > ?1 OR todos.completed_at > ?1
              GROUP BY projects.id, projects.name
              ORDER BY total DESC, projects.name
              LIMIT 10",
            [cut_off],
        )
    }

    /// The ten projects that have run longest, with their running time in days.
    pub fn longest_running_projects(&self, now: Timestamp) -> Result<Vec<(Project, i64)>> {
        let clock = load_clock(&self.conn)?;
        let mut projects: Vec<(Project, i64)> = self
            .projects()?
            .into_iter()
            .map(|project| {
                let days = project.running_time(now, &clock);
                (project, days)
            })
            .collect();
        // Longest first; among equals the most recently created first, which is
        // what Rails' reversed stable sort gives.
        projects.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then(b.0.created_at.cmp(&a.0.created_at))
                .then(b.0.id.cmp(&a.0.id))
        });
        projects.truncate(10);
        Ok(projects)
    }

    /// The hundred most used tags on todos. With `since`, only todos created
    /// or completed after it count.
    pub fn tag_cloud(&self, since: Option<Timestamp>) -> Result<TagCloud> {
        let cut_off = since.map_or_else(String::new, time::to_db);
        let mut stmt = self.conn.prepare(
            "SELECT tags.name, count(*) AS total
               FROM tags
               JOIN todo_tags link ON link.tag_id = tags.id
               JOIN todos ON todos.id = link.todo_id
              WHERE ?1 = '' OR todos.created_at > ?1 OR todos.completed_at > ?1
              GROUP BY tags.id, tags.name
              ORDER BY total DESC, tags.name
              LIMIT 100",
        )?;
        let tags = stmt
            .query_map(params![cut_off], |row| {
                Ok(TagCount {
                    name: row.get(0)?,
                    count: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(TagCloud::new(tags))
    }
}
