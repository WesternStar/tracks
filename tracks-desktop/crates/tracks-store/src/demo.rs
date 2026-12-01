//! Demo data: a believable two years of GTD history.
//!
//! Used during development to fill the stats, calendar and done screens, and
//! offered on first run as sample data. The data is generated, not stored: the
//! same `now` always produces the same database.
//!
//! History cannot be made through the normal operations, which stamp
//! everything with the current time, so most rows are inserted directly. The
//! schema's constraints still apply, and the recurring series are created the
//! normal way so their first todos are real.

use jiff::civil::Weekday;
use jiff::{Timestamp, ToSpan};
use rusqlite::{Transaction, params};
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, WeekdaySet};
use tracks_core::time;

use crate::prefs::load_clock;
use crate::recurring::{NewRecurringTodo, create_series};
use crate::{Result, Store, StoreError};

const TODO_COUNT: usize = 420;
const HISTORY_DAYS: u64 = 730;

/// A small deterministic generator (SplitMix64). Not for anything but demo
/// data: it keeps the seed reproducible without a dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// True with the given percentage chance.
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

// (name, state)
const CONTEXTS: [(&str, &str); 8] = [
    ("office", "active"),
    ("home", "active"),
    ("phone", "active"),
    ("errands", "active"),
    ("computer", "active"),
    ("agenda", "active"),
    ("waiting for", "active"),
    ("someday maybe", "hidden"),
];

// (name, description, state, days ago created)
const PROJECTS: [(&str, &str, &str, u64); 12] = [
    (
        "Renovate the kitchen",
        "New worktops, repaint, replace the extractor.",
        "active",
        400,
    ),
    (
        "Plan summer holiday",
        "Two weeks, somewhere with mountains.",
        "active",
        120,
    ),
    ("Launch the newsletter", "", "active", 300),
    (
        "Learn to sail",
        "Day skipper certificate by next year.",
        "active",
        520,
    ),
    ("Tax return", "", "active", 60),
    ("Garden redesign", "Raised beds and a pond.", "active", 200),
    ("Migrate the home server", "", "active", 90),
    (
        "Write the conference talk",
        "Thirty minutes on time zones.",
        "active",
        45,
    ),
    (
        "Restore the old bicycle",
        "On hold until the garage is cleared.",
        "hidden",
        600,
    ),
    ("Move house", "", "completed", 700),
    ("Run a half marathon", "", "completed", 650),
    ("Replace the car", "", "completed", 500),
];

const VERBS: [&str; 16] = [
    "Call",
    "Email",
    "Buy",
    "Book",
    "Review",
    "Draft",
    "Fix",
    "Order",
    "Schedule",
    "Research",
    "Clean",
    "Pay",
    "Renew",
    "Return",
    "Update",
    "Ask about",
];

const OBJECTS: [&str; 24] = [
    "the plumber",
    "the quarterly report",
    "train tickets",
    "the dentist",
    "paint samples",
    "the insurance policy",
    "the backup drive",
    "the project plan",
    "a birthday present",
    "the meeting notes",
    "the tax forms",
    "the garden tools",
    "the spare key",
    "the invoice",
    "the travel guide",
    "the bike tyres",
    "the router",
    "the slides",
    "the venue",
    "the library books",
    "the gym membership",
    "the passport",
    "the newsletter draft",
    "the seed catalogue",
];

const TAGS: [&str; 10] = [
    "urgent",
    "quick",
    "money",
    "family",
    "health",
    "waiting",
    "idea",
    "weekend",
    "deep work",
    "low energy",
];

const NOTES: [&str; 5] = [
    "Check the opening hours first.",
    "Reference number is in the confirmation email.",
    "Ask for a written quote.",
    "Bring the old one for comparison.",
    "See the shared folder for the latest version.",
];

fn ago(now: Timestamp, seconds: u64) -> Timestamp {
    now.checked_sub((seconds as i64).seconds())
        .expect("within two years of now")
}

fn ahead_days(now: Timestamp, days: i64) -> Timestamp {
    now.checked_add((days * 24).hours())
        .expect("within a few months of now")
}

struct Demo<'a> {
    tx: &'a Transaction<'a>,
    rng: Rng,
    now: Timestamp,
}

impl Demo<'_> {
    fn contexts(&self) -> Result<Vec<i64>> {
        let created = time::to_db(ago(self.now, HISTORY_DAYS * 86_400));
        let mut ids = Vec::new();
        for (position, (name, state)) in CONTEXTS.iter().enumerate() {
            self.tx.execute(
                "INSERT INTO contexts (name, position, state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![name, position as i64 + 1, state, created],
            )?;
            ids.push(self.tx.last_insert_rowid());
        }
        Ok(ids)
    }

    /// Returns (id, state, created seconds ago) per project.
    fn projects(&mut self, contexts: &[i64]) -> Result<Vec<(i64, &'static str, u64)>> {
        let mut out = Vec::new();
        let mut positions = [0i64; 3];
        for (name, description, state, days_ago) in PROJECTS {
            let slot = match state {
                "active" => 0,
                "hidden" => 1,
                _ => 2,
            };
            positions[slot] += 1;
            let created_ago = days_ago * 86_400;
            let created = time::to_db(ago(self.now, created_ago));
            // Completed projects finished a while after they started.
            let completed =
                (state == "completed").then(|| time::to_db(ago(self.now, created_ago / 3)));
            // Some projects have been reviewed recently, some not for a while.
            let reviewed = time::to_db(ago(self.now, self.rng.below(40) * 86_400));
            let default_context = self.rng.chance(60).then(|| *self.rng.pick(&contexts[..7]));
            let default_tags = self.rng.chance(25).then(|| *self.rng.pick(&TAGS));
            self.tx.execute(
                "INSERT INTO projects (name, description, position, state, default_context_id,
                                       default_tags, completed_at, last_reviewed, created_at,
                                       updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    name,
                    description,
                    positions[slot],
                    state,
                    default_context,
                    default_tags,
                    completed,
                    reviewed,
                    created
                ],
            )?;
            out.push((self.tx.last_insert_rowid(), state, created_ago));
        }
        Ok(out)
    }

    fn todos(&mut self, contexts: &[i64], projects: &[(i64, &'static str, u64)]) -> Result<()> {
        let mut insert = self.tx.prepare(
            "INSERT INTO todos (context_id, project_id, description, notes, state, starred, due,
                                show_from, completed_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        let mut link_tag = self
            .tx
            .prepare("INSERT OR IGNORE INTO todo_tags (todo_id, tag_id) VALUES (?1, ?2)")?;
        let mut tag_ids = Vec::new();
        for name in TAGS {
            self.tx.execute(
                "INSERT INTO tags (name, created_at, updated_at) VALUES (?1, ?2, ?2)",
                params![name, time::to_db(ago(self.now, HISTORY_DAYS * 86_400))],
            )?;
            tag_ids.push(self.tx.last_insert_rowid());
        }

        // Open, active todos that a later one may be made to wait on.
        let mut can_block: Vec<i64> = Vec::new();
        let mut dependencies: Vec<(i64, i64)> = Vec::new();

        for index in 0..TODO_COUNT {
            let project = self.rng.chance(70).then(|| *self.rng.pick(projects));
            // The last few are fresh: created in the last three days.
            let recent = index >= TODO_COUNT - 12;
            let mut created_ago = if recent {
                self.rng.below(3 * 86_400)
            } else {
                // Mostly during waking hours.
                self.rng.below(HISTORY_DAYS) * 86_400 + 5 * 3600 + self.rng.below(15 * 3600)
            };
            if let Some((_, _, project_created_ago)) = project {
                created_ago = created_ago
                    .min(project_created_ago.saturating_sub(3600))
                    .max(60);
            }
            let created_ago = created_ago.max(60);

            let project_state = project.map(|(_, state, _)| state);
            let in_hidden_context = self.rng.chance(4);
            let context = if in_hidden_context {
                contexts[7]
            } else {
                *self.rng.pick(&contexts[..7])
            };

            let completes = match project_state {
                Some("completed") => true,
                _ if in_hidden_context => false,
                _ if recent => index % 2 == 0,
                _ => self.rng.chance(72),
            };

            let mut state = "active";
            let mut completed_at = None;
            let mut show_from = None;
            let mut due = None;
            if completes {
                // Most things get done within days; a few take months.
                let slow = self.rng.below(1000) as f64 / 1000.0;
                let took = (slow * slow * slow * 90.0 * 86_400.0) as u64 + self.rng.below(6 * 3600);
                let mut completed_ago = created_ago.saturating_sub(took.max(300));
                if let Some("completed") = project_state {
                    // Before the project itself was completed.
                    let (_, _, project_created_ago) = project.expect("a completed project");
                    completed_ago = completed_ago.max(project_created_ago / 3 + 60);
                    if completed_ago >= created_ago {
                        completed_ago = created_ago - 30;
                    }
                }
                state = "completed";
                completed_at = Some(ago(self.now, completed_ago));
                if self.rng.chance(30) {
                    due = Some(ago(
                        self.now,
                        completed_ago.saturating_sub(self.rng.below(5 * 86_400)),
                    ));
                }
            } else {
                if self.rng.chance(35) {
                    // From a few days overdue to six weeks ahead.
                    due = Some(ahead_days(self.now, self.rng.below(50) as i64 - 5));
                }
                if self.rng.chance(12) {
                    state = "deferred";
                    let returns_in = 1 + self.rng.below(30) as i64;
                    show_from = Some(ahead_days(self.now, returns_in));
                    // A todo is not hidden past its own due date.
                    if due.is_some() {
                        due = Some(ahead_days(
                            self.now,
                            returns_in + 1 + self.rng.below(14) as i64,
                        ));
                    }
                } else if self.rng.chance(9) && !can_block.is_empty() {
                    state = "pending";
                }
            }

            let description = format!("{} {}", self.rng.pick(&VERBS), self.rng.pick(&OBJECTS));
            let notes = self.rng.chance(15).then(|| *self.rng.pick(&NOTES));
            let starred = state != "completed" && self.rng.chance(6);
            let created = time::to_db(ago(self.now, created_ago));
            let updated = completed_at.map_or_else(|| created.clone(), time::to_db);
            insert.execute(params![
                context,
                project.map(|(id, _, _)| id),
                description,
                notes,
                state,
                starred,
                due.map(time::to_db),
                show_from.map(time::to_db),
                completed_at.map(time::to_db),
                created,
                updated,
            ])?;
            let id = self.tx.last_insert_rowid();

            match state {
                "pending" => dependencies.push((*self.rng.pick(&can_block), id)),
                "active" => can_block.push(id),
                _ => {}
            }
            if self.rng.chance(40) {
                for _ in 0..=self.rng.below(2) {
                    link_tag.execute(params![id, self.rng.pick(&tag_ids)])?;
                }
            }
        }

        for (predecessor, successor) in dependencies {
            self.tx.execute(
                "INSERT INTO dependencies (predecessor_id, successor_id) VALUES (?1, ?2)",
                params![predecessor, successor],
            )?;
        }
        Ok(())
    }

    fn notes(&mut self, projects: &[(i64, &'static str, u64)]) -> Result<()> {
        let bodies = [
            "Quotes so far:\n\n- Smith & Sons: awaiting\n- Kitchen Co: **too high**",
            "Ideas: the Dolomites, the Pyrenees, or the Tatra mountains.",
            "First issue should explain *why* this exists.",
            "Remember the tide tables are in UTC.",
            "Receipts are in the blue folder.",
            "Pond liner needs to be at least 4 by 3 metres.",
        ];
        for (index, body) in bodies.iter().enumerate() {
            let (project_id, _, created_ago) = projects[index];
            let at = time::to_db(ago(self.now, self.rng.below(created_ago.max(2))));
            self.tx.execute(
                "INSERT INTO notes (project_id, body, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3)",
                params![project_id, body, at],
            )?;
        }
        Ok(())
    }
}

impl Store {
    /// Fill an empty database with demo data. See the module documentation.
    ///
    /// Fails with [`StoreError::NotEmpty`] if any data is present.
    pub fn load_demo_seed(&mut self, now: Timestamp) -> Result<()> {
        if !self.is_empty()? {
            return Err(StoreError::NotEmpty);
        }
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        {
            let mut demo = Demo {
                tx: &tx,
                rng: Rng(0x7472_6163_6b73),
                now,
            };
            let contexts = demo.contexts()?;
            let projects = demo.projects(&contexts)?;
            demo.todos(&contexts, &projects)?;
            demo.notes(&projects)?;

            let series = |description: &str, context: i64, project, pattern, show_days_before| {
                NewRecurringTodo {
                    description: description.to_owned(),
                    notes: None,
                    context_id: context,
                    project_id: project,
                    recurrence: Recurrence {
                        start_from: None,
                        ends: Ends::Never,
                        target: Target::DueDate { show_days_before },
                        pattern,
                    },
                    tags: None,
                }
            };
            let weekly_review = Pattern::Weekly {
                interval: 1,
                days: WeekdaySet::new([Weekday::Friday]).expect("one day is not empty"),
            };
            for new in [
                series(
                    "Process the inbox to zero",
                    contexts[0],
                    None,
                    Pattern::WorkDays,
                    None,
                ),
                series("Weekly review", contexts[4], None, weekly_review, None),
                series(
                    "Pay the credit card bill",
                    contexts[4],
                    Some(projects[4].0),
                    Pattern::Monthly {
                        interval: 1,
                        day: DayInMonth::Fixed(25),
                    },
                    Some(5),
                ),
            ] {
                create_series(&tx, &new, now, &clock)?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
