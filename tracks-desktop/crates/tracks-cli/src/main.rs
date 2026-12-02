mod notes;
mod sync;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::{Args, Parser, Subcommand};
use directories::ProjectDirs;
use jiff::Timestamp;
use jiff::civil::Date;
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, WeekdaySet};
use tracks_core::{Todo, TodoState, UserClock};
use tracks_store::{
    NewProject, NewRecurringTodo, NewTodo, Period, Running, Store, StoreError, TodoFilter,
    inspect_backup,
};

#[derive(Parser)]
#[command(
    name = "tracks",
    version,
    about = "Tracks GTD, command-line development front end"
)]
struct Cli {
    /// Database file. Defaults to tracks.db in the per-user data directory.
    #[arg(long, global = true, value_name = "FILE")]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the database if it does not exist and bring its schema up to date.
    Init,
    /// Load the test seed data into an empty database.
    Seed,
    /// Load two years of generated demo data into an empty database.
    Demo,
    /// List active todos grouped by context.
    List,
    /// List deferred and blocked todos.
    Tickler,
    /// List uncompleted todos hidden by their context or project.
    Hidden,
    /// List next actions carrying a tag.
    Tagged { tag: String },
    /// List starred next actions.
    Starred,
    /// List completed todos: today, this week and this month, or every one with --all.
    Done {
        /// Mark this todo done instead of listing.
        id: Option<i64>,
        /// List every completed todo, newest first, a page at a time.
        #[arg(long, conflicts_with = "id")]
        all: bool,
        #[arg(long, default_value_t = 1, requires = "all")]
        page: u32,
    },
    /// List open todos by due date.
    Calendar,
    /// List projects as the review screen groups them.
    Review,
    /// Search todos, projects, notes, contexts and tags.
    Search { terms: String },
    /// Print statistics.
    Stats,
    /// Write todos or notes as CSV, or next actions as an iCalendar file.
    Export {
        #[arg(value_enum)]
        what: ExportKind,
        /// Write to this file instead of standard output.
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Write a backup of the whole database to a file.
    Backup { file: PathBuf },
    /// Replace everything in the database with the contents of a backup.
    Restore { file: PathBuf },
    /// Show one todo in full.
    Show { id: i64 },
    /// Add a todo.
    Add(AddArgs),
    /// Undo a completion.
    Reopen { id: i64 },
    /// Hide a todo until a number of days from now (or from its current show-from date).
    Defer {
        id: i64,
        #[arg(default_value_t = 1)]
        days: i64,
    },
    /// Make a todo wait until another is done.
    Block {
        id: i64,
        /// The todo that must be done first.
        #[arg(long = "on", value_name = "ID")]
        on: i64,
    },
    /// Stop a todo waiting on another.
    Unblock {
        id: i64,
        #[arg(long = "on", value_name = "ID")]
        on: i64,
    },
    /// Replace a todo's tags with a comma-separated list.
    Tag { id: i64, tags: String },
    /// Star or unstar a todo.
    Star { id: i64 },
    /// Delete a todo.
    Rm { id: i64 },
    /// List contexts.
    Contexts,
    /// Add a context.
    AddContext { name: String },
    /// List projects.
    Projects,
    /// Add a project.
    AddProject {
        name: String,
        #[arg(short, long)]
        description: Option<String>,
        /// Context for new todos in the project that name none.
        #[arg(short, long)]
        context: Option<String>,
        /// Comma-separated tags for new todos in the project.
        #[arg(short, long)]
        tags: Option<String>,
    },
    /// Project notes: list, add, show, edit and delete.
    #[command(subcommand)]
    Note(notes::NoteCommand),
    /// Add a recurring todo and generate its first todo.
    Recur(RecurArgs),
    /// List recurring todos.
    Recurring,
    /// Sync with your other devices through Google Drive, or through a folder.
    Sync(sync::SyncArgs),
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ExportKind {
    Todos,
    Notes,
    Ical,
}

#[derive(Args)]
struct AddArgs {
    description: String,
    /// Context name. Optional when the project has a default context.
    #[arg(short, long)]
    context: Option<String>,
    /// Project name.
    #[arg(short, long)]
    project: Option<String>,
    /// Due date, YYYY-MM-DD.
    #[arg(long)]
    due: Option<Date>,
    /// Hide until this date, YYYY-MM-DD.
    #[arg(long)]
    show_from: Option<Date>,
    /// Comma-separated tags.
    #[arg(short, long)]
    tags: Option<String>,
    #[arg(long)]
    notes: Option<String>,
}

#[derive(Args)]
struct RecurArgs {
    description: String,
    /// Context name.
    #[arg(short, long)]
    context: String,
    #[arg(short, long)]
    project: Option<String>,
    #[arg(short, long)]
    tags: Option<String>,

    #[command(flatten)]
    pattern: PatternArgs,

    /// Repeat every N days, weeks or months.
    #[arg(long, default_value_t = 1, value_name = "N")]
    every: i64,
    /// Stop after this many todos.
    #[arg(long, value_name = "N")]
    times: Option<i64>,
    /// Keep each todo in the tickler until this many days before it is due.
    #[arg(long, value_name = "DAYS")]
    show_days_before: Option<i64>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct PatternArgs {
    /// Every N days (see --every).
    #[arg(long)]
    daily: bool,
    /// Every Monday to Friday.
    #[arg(long)]
    workdays: bool,
    /// Weekly on these days: seven characters, Sunday first, space for "off". Example: " m w f ".
    #[arg(long, value_name = "MASK")]
    weekly: Option<String>,
    /// Monthly on this day of the month.
    #[arg(long, value_name = "DAY")]
    monthly: Option<i64>,
    /// Yearly on this date, MM-DD.
    #[arg(long, value_name = "MM-DD")]
    yearly: Option<String>,
}

impl RecurArgs {
    fn recurrence(&self) -> Result<Recurrence> {
        let p = &self.pattern;
        let pattern = if p.workdays {
            Pattern::WorkDays
        } else if let Some(mask) = &p.weekly {
            Pattern::weekly(self.every, WeekdaySet::from_mask(mask)?)?
        } else if let Some(day) = p.monthly {
            Pattern::monthly(self.every, DayInMonth::fixed(day)?)?
        } else if let Some(date) = &p.yearly {
            let (month, day) = date
                .split_once('-')
                .and_then(|(m, d)| Some((m.parse().ok()?, d.parse().ok()?)))
                .with_context(|| format!("--yearly takes MM-DD, got {date:?}"))?;
            Pattern::yearly(month, DayInMonth::fixed(day)?)?
        } else {
            Pattern::every_n_days(self.every)?
        };
        Ok(Recurrence {
            start_from: None,
            ends: match self.times {
                Some(n) => Ends::after_occurrences(n)?,
                None => Ends::Never,
            },
            target: Target::due_date(self.show_days_before)?,
            pattern,
        })
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = match cli.db {
        Some(path) => path,
        None => default_db_path()?,
    };
    let now = Timestamp::now();

    // Commands that create the database are handled first; everything else
    // requires it to exist, so a mistyped path is an error and not a new file.
    match cli.command {
        Command::Init => {
            let store = open(&path, true)?;
            println!(
                "{} (schema version {})",
                path.display(),
                store.schema_version()?
            );
            return Ok(());
        }
        Command::Seed | Command::Demo => {
            let mut store = open(&path, true)?;
            let loaded = match cli.command {
                Command::Demo => store.load_demo_seed(now),
                _ => store.load_test_seed(now),
            };
            return match loaded {
                Ok(()) => {
                    println!("Loaded seed data into {}", path.display());
                    Ok(())
                }
                Err(StoreError::NotEmpty) => bail!(
                    "{} already contains data; seed only loads into an empty database",
                    path.display()
                ),
                Err(err) => Err(err.into()),
            };
        }
        _ => {}
    }

    let mut store = open(&path, false)?;
    let clock = store.clock()?;
    // Bring back anything whose show-from time has come, as the app will on start-up.
    for todo in store.activate_ready_todos(now)? {
        println!("Back from the tickler: {}", line(&todo, &clock));
    }

    match cli.command {
        Command::Init | Command::Seed | Command::Demo => unreachable!("handled above"),
        Command::Sync(args) => sync::run(args, &mut store, &path, now)?,
        Command::Note(command) => notes::run(command, &mut store, &clock, now)?,
        Command::List => {
            let home = store.home()?;
            if home.is_empty() {
                println!("No active todos.");
            }
            for (index, group) in home.iter().enumerate() {
                if index > 0 {
                    println!();
                }
                println!("{} ({})", group.context.name, group.todos.len());
                for todo in &group.todos {
                    println!("  {}", line(todo, &clock));
                }
            }
        }
        Command::Tickler => {
            let todos = store.tickler()?;
            if todos.is_empty() {
                println!("The tickler is empty.");
            }
            for todo in &todos {
                println!("{}", line(todo, &clock));
            }
        }
        Command::Show { id } => show(&store, id, &clock)?,
        Command::Add(args) => {
            let context_id = args
                .context
                .as_deref()
                .map(|name| context_id(&store, name))
                .transpose()?;
            let project_id = args
                .project
                .as_deref()
                .map(|name| project_id(&store, name))
                .transpose()?;
            let todo = store.create_todo(
                NewTodo {
                    description: args.description,
                    notes: args.notes,
                    context_id,
                    project_id,
                    due: args.due,
                    show_from: args.show_from,
                    tags: args.tags,
                    starred: false,
                },
                now,
            )?;
            println!("Added {}", line(&todo, &clock));
        }
        Command::Hidden => print_todos(&store.hidden_todos()?, &clock, "Nothing is hidden."),
        Command::Tagged { tag } => {
            let todos = store.find_todos(&TodoFilter::next_actions().tagged(&tag))?;
            print_todos(&todos, &clock, "No next actions with that tag.");
        }
        Command::Starred => {
            let filter = TodoFilter {
                starred: Some(true),
                ..TodoFilter::next_actions()
            };
            print_todos(
                &store.find_todos(&filter)?,
                &clock,
                "No starred next actions.",
            );
        }
        Command::Done {
            id: None,
            all: true,
            page,
        } => {
            let found = store.all_done(&TodoFilter::default(), page, 20)?;
            let pages = found.total.div_ceil(20).max(1);
            println!(
                "Completed todos, page {page} of {pages} ({} in all)",
                found.total
            );
            print_todos(&found.todos, &clock, "Nothing on this page.");
        }
        Command::Done { id: None, .. } => {
            let done = store.done(&TodoFilter::default(), now)?;
            section("Today", &done.today, &clock);
            section("Earlier this week", &done.rest_of_week, &clock);
            section("Earlier this month", &done.rest_of_month, &clock);
            if done.is_empty() {
                println!("Nothing completed this month.");
            }
        }
        Command::Calendar => {
            let calendar = store.calendar(now)?;
            section("Due today or overdue", &calendar.due_today, &clock);
            section("Due this week", &calendar.due_this_week, &clock);
            section("Due next week", &calendar.due_next_week, &clock);
            section("Due this month", &calendar.due_this_month, &clock);
            section("Due later", &calendar.due_after_this_month, &clock);
        }
        Command::Review => {
            let review = store.review(now)?;
            for (title, projects) in [
                ("Needs review", &review.needs_review),
                ("Stalled", &review.stalled),
                ("Blocked", &review.blocked),
                ("Current", &review.current),
            ] {
                if !projects.is_empty() {
                    println!("{title} ({})", projects.len());
                    for project in projects {
                        println!("  [{:>3}] {}", project.id, project.name);
                    }
                }
            }
        }
        Command::Search { terms } => {
            let found = store.search(&terms)?;
            section("Open todos", &found.open_todos, &clock);
            section("Completed todos", &found.completed_todos, &clock);
            names("Projects", found.projects.iter().map(|p| p.name.as_str()));
            names(
                "Notes",
                found
                    .notes
                    .iter()
                    .map(|n| n.body.lines().next().unwrap_or("")),
            );
            names("Contexts", found.contexts.iter().map(|c| c.name.as_str()));
            names("Tags", found.tags.iter().map(String::as_str));
            println!("{} found", found.number_of_finds());
        }
        Command::Stats => stats(&store, now)?,
        Command::Export { what, output } => {
            let mut out: Box<dyn std::io::Write> = match &output {
                Some(file) => Box::new(
                    std::fs::File::create(file)
                        .with_context(|| format!("creating {}", file.display()))?,
                ),
                None => Box::new(std::io::stdout().lock()),
            };
            match what {
                ExportKind::Todos => store.export_todos_csv(&mut out)?,
                ExportKind::Notes => store.export_notes_csv(&mut out)?,
                ExportKind::Ical => store.export_ical(&mut out)?,
            }
            if let Some(file) = output {
                println!("Wrote {}", file.display());
            }
        }
        Command::Backup { file } => {
            store.backup_to(&file)?;
            let info = inspect_backup(&file)?;
            println!(
                "Backed up to {} ({} todos, {} projects, {} contexts)",
                file.display(),
                info.todos,
                info.projects,
                info.contexts
            );
        }
        Command::Restore { file } => {
            // Check the backup before touching anything, then keep a copy of
            // what is about to be replaced.
            inspect_backup(&file)?;
            let dir = path.parent().unwrap_or(Path::new(".")).join("backups");
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            let safety = dir.join(format!(
                "before-restore-{}.db",
                now.strftime("%Y%m%dT%H%M%SZ")
            ));
            store.backup_to(&safety)?;
            let info = store.restore_from(&file)?;
            println!(
                "Restored {} todos, {} projects and {} contexts from {}",
                info.todos,
                info.projects,
                info.contexts,
                file.display()
            );
            println!("The previous contents were saved to {}", safety.display());
        }
        Command::Done { id: Some(id), .. } => {
            let done = store.complete_todo(id, now)?;
            println!("Done {}", line(&done.todo, &clock));
            for todo in &done.unblocked {
                println!("Unblocked {}", line(todo, &clock));
            }
            if let Some(next) = &done.next_recurring {
                println!("Next in series {}", line(next, &clock));
            }
        }
        Command::Reopen { id } => {
            let reopened = store.reopen_todo(id, now)?;
            println!("Reopened {}", line(&reopened.todo, &clock));
            for todo in &reopened.blocked {
                println!("Blocked again {}", line(todo, &clock));
            }
        }
        Command::Defer { id, days } => {
            println!(
                "Deferred {}",
                line(&store.defer_todo(id, days, now)?, &clock)
            );
        }
        Command::Block { id, on } => {
            println!("{}", line(&store.add_predecessor(id, on, now)?, &clock));
        }
        Command::Unblock { id, on } => {
            println!("{}", line(&store.remove_predecessor(id, on, now)?, &clock));
        }
        Command::Tag { id, tags } => {
            let names = store.set_todo_tags(id, &tags, now)?;
            println!(
                "Tags on {id}: {}",
                if names.is_empty() {
                    "(none)".into()
                } else {
                    names.join(", ")
                }
            );
        }
        Command::Star { id } => println!("{}", line(&store.toggle_star(id, now)?, &clock)),
        Command::Rm { id } => {
            let deleted = store.delete_todo(id, now)?;
            println!("Deleted {id}");
            for todo in &deleted.unblocked {
                println!("Unblocked {}", line(todo, &clock));
            }
            if let Some(next) = &deleted.next_recurring {
                println!("Next in series {}", line(next, &clock));
            }
        }
        Command::Contexts => {
            for context in store.contexts()? {
                println!("[{:>3}] {} ({})", context.id, context.name, context.state);
            }
        }
        Command::AddContext { name } => {
            let context = store.create_context(&name, now)?;
            println!("Added context [{}] {}", context.id, context.name);
        }
        Command::Projects => {
            for project in store.projects()? {
                let status = store.project_status(project.id, now)?;
                let mut flags = vec![project.state.to_string()];
                if status.needs_review {
                    flags.push("needs review".into());
                }
                if status.blocked {
                    flags.push("blocked".into());
                }
                if status.stalled {
                    flags.push("stalled".into());
                }
                println!(
                    "[{:>3}] {} ({})",
                    project.id,
                    project.name,
                    flags.join(", ")
                );
            }
        }
        Command::AddProject {
            name,
            description,
            context,
            tags,
        } => {
            let default_context_id = context
                .as_deref()
                .map(|name| context_id(&store, name))
                .transpose()?;
            let project = store.create_project(
                NewProject {
                    name,
                    description,
                    default_context_id,
                    default_tags: tags,
                },
                now,
            )?;
            println!("Added project [{}] {}", project.id, project.name);
        }
        Command::Recur(args) => {
            let recurrence = args.recurrence()?;
            let context_id = context_id(&store, &args.context)?;
            let project_id = args
                .project
                .as_deref()
                .map(|name| project_id(&store, name))
                .transpose()?;
            let (series, todo) = store.create_recurring_todo(
                NewRecurringTodo {
                    description: args.description,
                    notes: None,
                    context_id,
                    project_id,
                    recurrence,
                    tags: args.tags,
                },
                now,
            )?;
            println!(
                "Added recurring todo [{}] {}",
                series.id, series.description
            );
            println!("First {}", line(&todo, &clock));
        }
        Command::Recurring => {
            for series in store.recurring_todos()? {
                println!(
                    "[{:>3}] {} ({}, {}, generated {})",
                    series.id,
                    series.description,
                    series.recurrence.pattern.period(),
                    series.state,
                    series.occurrences_count
                );
            }
        }
    }
    Ok(())
}

fn open(path: &Path, create: bool) -> Result<Store> {
    if !path.exists() {
        if !create {
            bail!("no database at {}; run `tracks init` first", path.display());
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }
    Store::open(path).with_context(|| format!("opening {}", path.display()))
}

fn default_db_path() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("", "", "tracks-desktop")
        .context("could not determine a data directory; pass --db")?;
    Ok(dirs.data_dir().join("tracks.db"))
}

fn context_id(store: &Store, name: &str) -> Result<i64> {
    match store.context_by_name(name)? {
        Some(context) => Ok(context.id),
        None => bail!("no context named {name:?}; see `tracks contexts`"),
    }
}

fn project_id(store: &Store, name: &str) -> Result<i64> {
    match store.project_by_name(name)? {
        Some(project) => Ok(project.id),
        None => bail!("no project named {name:?}; see `tracks projects`"),
    }
}

/// One line for a todo, with dates in the user's time zone.
fn line(todo: &Todo, clock: &UserClock) -> String {
    let mut out = format!("[{:>3}] ", todo.id);
    if todo.starred {
        out.push_str("* ");
    }
    out.push_str(&todo.description);
    let mut notes = Vec::new();
    if todo.state != TodoState::Active {
        notes.push(todo.state.to_string());
    }
    if let Some(due) = todo.due {
        notes.push(format!("due {}", clock.date(due)));
    }
    if let Some(show_from) = todo.show_from {
        notes.push(format!("shows {}", clock.date(show_from)));
    }
    if !notes.is_empty() {
        out.push_str(&format!(" ({})", notes.join(", ")));
    }
    out
}

fn print_todos(todos: &[Todo], clock: &UserClock, when_empty: &str) {
    if todos.is_empty() {
        println!("{when_empty}");
    }
    for todo in todos {
        println!("{}", line(todo, clock));
    }
}

/// A titled list, printed only when it has entries.
fn section(title: &str, todos: &[Todo], clock: &UserClock) {
    if todos.is_empty() {
        return;
    }
    println!("{title} ({})", todos.len());
    for todo in todos {
        println!("  {}", line(todo, clock));
    }
}

fn names<'a>(title: &str, items: impl Iterator<Item = &'a str>) {
    let items: Vec<&str> = items.collect();
    if items.is_empty() {
        return;
    }
    println!("{title} ({})", items.len());
    for item in items {
        println!("  {item}");
    }
}

/// A row of small numbers as a bar of block characters, scaled to the largest.
fn spark(values: &[u32]) -> String {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    values
        .iter()
        .map(|v| BLOCKS[(*v as usize * 7).div_ceil(max as usize).min(7)])
        .collect()
}

fn stats(store: &Store, now: Timestamp) -> Result<()> {
    let totals = store.totals()?;
    println!(
        "Todos: {} ({} completed, {} open, of which {} deferred and {} blocked)",
        totals.all_actions,
        totals.completed_actions,
        totals.incomplete_actions,
        totals.deferred_actions,
        totals.blocked_actions
    );
    println!(
        "Projects: {} ({} active, {} hidden, {} completed)",
        totals.projects, totals.active_projects, totals.hidden_projects, totals.completed_projects
    );
    println!(
        "Contexts: {} ({} visible, {} hidden)",
        totals.contexts, totals.visible_contexts, totals.hidden_contexts
    );
    println!("Tags: {} uses of {} tags", totals.tags, totals.unique_tags);

    let recent = store.recent_counts(now)?;
    println!(
        "Last 30 days: {} created, {} completed. Last 12 months: {} created, {} completed.",
        recent.created_last_30_days,
        recent.done_last_30_days,
        recent.created_last_12_months,
        recent.done_last_12_months
    );
    let ttc = store.time_to_complete()?;
    println!(
        "Time to complete: average {} days, longest {} days, shortest {}",
        ttc.avg,
        ttc.max,
        ttc.min_text()
    );

    // Charts read left to right from the past to now, so the series are reversed.
    let oldest_first = |values: &[u32]| spark(&values.iter().rev().copied().collect::<Vec<_>>());
    let monthly = store.monthly_activity(now)?;
    println!();
    println!(
        "Last 13 months   created   {}",
        oldest_first(&monthly.created)
    );
    println!(
        "                 completed {}",
        oldest_first(&monthly.completed)
    );
    let daily = store.daily_activity(now)?;
    println!(
        "Last 31 days     created   {}",
        oldest_first(&daily.created)
    );
    println!(
        "                 completed {}",
        oldest_first(&daily.completed)
    );
    println!(
        "Open per week, last year   {}",
        oldest_first(&store.open_per_week(now)?)
    );

    let weekdays = store.by_day_of_week(Period::AllTime, now)?;
    println!(
        "By weekday (Sun-Sat) created   {}",
        spark(&weekdays.created)
    );
    println!(
        "                     completed {}",
        spark(&weekdays.completed)
    );
    let hours = store.by_hour_of_day(Period::AllTime, now)?;
    println!("By hour (0-23) created   {}", spark(&hours.created));
    println!("               completed {}", spark(&hours.completed));

    println!();
    println!(
        "Weeks to complete (0-10, then more)  {}",
        spark(&store.completion_time(now)?.counts)
    );
    println!(
        "Weeks open, all (0-52, then more)    {}",
        spark(&store.running_time(Running::All, now)?.counts)
    );
    println!(
        "Weeks open, next actions             {}",
        spark(&store.running_time(Running::Visible, now)?.counts)
    );

    println!();
    println!("Busiest contexts");
    for row in store.top_contexts(false, Some(5))? {
        println!("  {:>4}  {}", row.count, row.name);
    }
    println!("Busiest projects");
    for row in store.top_projects(None)?.iter().take(5) {
        println!("  {:>4}  {}", row.count, row.name);
    }
    println!("Longest running projects");
    for (project, days) in store.longest_running_projects(now)?.iter().take(5) {
        println!("  {days:>4} days  {}", project.name);
    }
    let cloud = store.tag_cloud(None)?;
    if !cloud.is_empty() {
        let tags: Vec<String> = cloud
            .tags
            .iter()
            .map(|tag| format!("{} ({})", tag.name, tag.count))
            .collect();
        println!("Tags: {}", tags.join(", "));
    }
    Ok(())
}

fn show(store: &Store, id: i64, clock: &UserClock) -> Result<()> {
    let todo = store.todo(id)?;
    println!("{}", line(&todo, clock));
    println!("  context: {}", store.context(todo.context_id)?.name);
    if let Some(project_id) = todo.project_id {
        println!("  project: {}", store.project(project_id)?.name);
    }
    let tags = store.todo_tags(id)?;
    if !tags.is_empty() {
        println!("  tags: {}", tags.join(", "));
    }
    let waits_on = store.predecessor_ids(id)?;
    if !waits_on.is_empty() {
        let ids: Vec<String> = waits_on.iter().map(i64::to_string).collect();
        println!("  waits on: {}", ids.join(", "));
    }
    if store.is_todo_hidden(id)? {
        println!("  hidden by its context or project");
    }
    if let Some(notes) = &todo.notes {
        println!("  notes: {notes}");
    }
    Ok(())
}
