# Tracks Desktop: Rust + SQLite Port Plan

Tracks today is a Rails 7.2 GTD web app: ~3.9k lines of models/lib, ~3.6k lines of
controllers, 183 view templates, 13 locales, 68 test files. This plan turns it into a
single-user, offline desktop application written in Rust with SQLite as the only store.

The guiding principle: **port the domain, not the framework.** Rails concerns
(sessions, HTTP formats, multi-user auth, mail ingestion, RSS feeds) go away or shrink.
The GTD domain logic (state machines, recurrence, dependencies, staleness, review,
stats) is ported faithfully and covered by the existing test cases.

This is a fresh start: there is no existing Tracks data to bring over. The app does not
import from, or stay schema-compatible with, the Rails application. That frees the
schema to be single-user and cleaned up, and removes the Rails interchange formats.

---

## 1. Architecture

Cargo workspace in `tracks-desktop/`, with three library/app crates and a CLI. The UI layer is kept thin so domain logic stays
out of Dioxus components and remains testable without a UI.

```
tracks-desktop/
  Cargo.toml                 # workspace
  crates/
    tracks-core/             # pure domain: types, state machines, recurrence, validation
    tracks-store/            # SQLite persistence, migrations, queries, seed data, export, backup
    tracks-cli/              # `tracks` binary: development front end until the UI exists
    tracks-app/              # desktop UI binary (Phase 3)
  tests/golden/              # recurrence dates generated once from the Rails code
```

### Dependency direction

`tracks-app -> tracks-store -> tracks-core`. Core has no SQLite or UI dependency, so
recurrence and state logic are unit-testable with plain structs.

### UI framework: Dioxus

The UI is built with **Dioxus (desktop renderer)**.

- Whole app stays in Rust, which matches the stated goal.
- Renders HTML/CSS in a system webview. Notes are Markdown rendered to HTML, the
  stats page is 14 Chart.js charts, and the main views are nested, reorderable lists.
  All of this is far cheaper in an HTML renderer than in a native widget toolkit.
- Much of the existing Bootstrap 3 / SCSS layout can be carried over as a starting point.

### Key crates

| Concern | Crate | Notes |
|---|---|---|
| UI | `dioxus` (desktop feature) | Rust components rendered in the system webview. |
| SQLite | `rusqlite` (feature `bundled`) | Statically links SQLite; no system dependency. `sqlx` is an option if async is wanted, but a desktop app has no need for it. |
| Migrations | `rusqlite_migration` | Numbered SQL files embedded in the binary. |
| Dates / time zones | `jiff` 1.x | Tracks stores UTC and renders in the user's preference time zone; `jiff` handles civil dates and zone math cleanly. |
| Serialization | `serde`, `csv` | CSV export; `serde` for UI state and the golden test files. |
| Notes rendering | `comrak` (Markdown) | Notes are Markdown from day one. See section 4, "Notes markup". |
| Autolinking | `linkify` | Replaces `rails_autolink`. |
| HTML sanitizing | `ammonia` | Replaces `sanitize`. |
| i18n | built in (`tracks-app/src/i18n.rs`) | Locale files generated from the Rails YAML. See Phase 5. |
| Charts | Chart.js inside the webview | Chart.js keeps the stats page visually identical. |
| iCal export | `icalendar` | Replaces `index.ics.erb`. |
| Error handling | `thiserror` (core/store), `anyhow` (app) | |

---

## 2. Data model and SQLite schema

The Rails schema is the starting point because the domain design is sound, but nothing
needs to stay compatible with it. The desktop schema is single-user and cleaned up.

### Tables

| Table | Derived from | Changes from Rails |
|---|---|---|
| `todos` | `todos` | No `user_id`. New `starred` boolean replaces the reserved "starred" tag. |
| `projects` | `projects` | No `user_id`. `default_tags` kept as text. |
| `contexts` | `contexts` | No `user_id`. |
| `recurring_todos` | `recurring_todos` | No `user_id`. Recurrence columns renamed (below). |
| `notes` | `notes` | No `user_id`. Body is Markdown. |
| `tags` | `tags` | No `user_id`. `name` unique, `COLLATE NOCASE`. |
| `todo_tags`, `recurring_todo_tags` | `taggings` | Two plain join tables replace the polymorphic `taggable_type` design. |
| `dependencies` | `dependencies` | `relationship_type` dropped; it was always "depends". |
| `attachments` | `attachments` | Metadata only; bytes live in the app data directory. |
| `preferences` | `preferences` | Single row. `sms_email`, `sms_context_id`, `mobile_todos_per_page` dropped. |

Not carried over: `users`, `sessions`, `open_id_authentication_*`, `tolk_*`, and the
Rails migration bookkeeping tables. `rusqlite_migration` tracks versions in SQLite's
`user_version`.

### Recurrence columns

Rails overloads `every_other1..3`, `every_count` and `recurrence_selector` with a
different meaning per period. The desktop schema names them for what they hold. The
mapping matters only for reading the Ruby source while porting:

| New column | Meaning | Rails column |
|---|---|---|
| `period` | daily / weekly / monthly / yearly | `recurring_period` |
| `interval` | every N days / weeks / months | `every_other1` (daily, weekly), `every_other2` (monthly) |
| `only_work_days` | daily: weekdays only | `only_work_days` |
| `weekdays` | weekly: 7-character day mask | `every_day` |
| `by_weekday` | monthly / yearly: false = fixed day, true = "Xth weekday" | `recurrence_selector` |
| `day_of_month` | fixed day X | `every_other1` (monthly, yearly) |
| `month` | yearly: month | `every_other2` (yearly) |
| `ordinal` | 1-4, 5 = last | `every_other3` |
| `weekday` | weekday for the "Xth weekday" form | `every_count` |

`target`, `show_from_delta`, `show_always`, `start_from`, `ends_on`, `end_date`,
`number_of_occurrences` and `occurrences_count` keep their names.

### Integrity

- `PRAGMA foreign_keys = ON`, with `ON DELETE CASCADE` on `dependencies`, the tag join
  tables, `attachments` and `notes`, replacing Rails' `dependent: :destroy` callbacks.
- `CHECK (state IN (...))` on the four state columns, and CHECKs that each recurrence
  period has the columns it needs.
- Indexes: `todos(state)`, `todos(context_id)`, `todos(project_id)`, `todos(due)`,
  `todos(show_from)`, `todos(completed_at)`, `todos(recurring_todo_id)`,
  `projects(state, position)`, `contexts(state, position)`; composite primary keys on
  the tag join tables.

### Core types

```rust
pub enum TodoState { Active, Deferred, Pending, Completed }
pub enum ProjectState { Active, Hidden, Completed }
pub enum ContextState { Active, Hidden, Closed }
pub enum RecurringState { Active, Completed }

pub struct Todo { id, context_id, project_id: Option<_>, description, notes, state, starred,
                  due, show_from, completed_at, recurring_todo_id, created_at, updated_at }
```

Timestamps are stored as RFC 3339 UTC text. Booleans are `0/1`.

---

## 3. Domain logic to port

This is the heart of the work. Each item lists the Rails source so the porter can
read the original.

### 3.1 Todo state machine (`app/models/todo.rb`)

Four states, four events, with guards that depend on predecessors and `show_from`:

- `defer`: active -> deferred
- `complete`: active|deferred|pending -> completed (sets `completed_at`)
- `activate`: deferred -> active; completed -> active or pending depending on
  uncompleted predecessors; pending -> active or deferred
- `block`: active|deferred -> pending

Also: `before_exit deferred` clears `show_from`; initial state is deferred when
`show_from` is in the future relative to the user's local date; validation that
`show_from` is not in the past when changed; description max 300, notes max 60,000.

Implement as a `transition(&mut self, Event, ctx: &TransitionContext) -> Result<(), StateError>`
where `TransitionContext` carries the uncompleted-predecessor count and "now" in the
user's zone. Keep it pure and table-driven so the existing `test/models/todo_test.rb`
cases port one to one.

### 3.2 Dependencies (`todo.rb` predecessor/successor handling, `dependency.rb`)

- Adding a predecessor that is not completed blocks the successor (`block`).
- Completing a todo activates each pending successor that now has no uncompleted
  predecessors (and respects their `show_from`).
- Removing the last uncompleted predecessor unblocks.
- Deleting a todo removes both sides of its dependencies and re-evaluates successors.
- Cycle prevention: Rails checks this in the controller; move it into core.

### 3.3 Recurrence (`app/models/recurring_todos/*`, `lib/todo_from_recurring_todo.rb`)

The most intricate piece. Four patterns, each with two sub-modes. Rails encodes them in
the `every_other1..3`, `every_count`, `every_day`, `recurrence_selector` and
`only_work_days` columns (documented in a comment block in `recurring_todo.rb`); see
section 2 for the renamed desktop columns:

- Daily: every N days, or every work day
- Weekly: every N weeks on a set of weekdays (`every_day` is a 7-char mask)
- Monthly: day X of every N months, or the Xth weekday of every N months
- Yearly: day X of month Y, or the Xth weekday of month Y

Plus: `target` (due date vs show-from), `show_from_delta`, `show_always`,
`ends_on` (`no_end_date` / `ends_on_number_of_times` / `ends_on_end_date`),
`number_of_occurrences`, `occurrences_count`, `start_from`.

Port as `enum RecurrencePattern` with a `next_occurrence(after: Date) -> Option<Date>`
and `build_todo(&RecurringTodo, when) -> Todo`. The trigger points are the same as
Rails: on completion of a generated todo, and on app start / daily tick
(`User#find_and_activate_ready` and `check_deferred`).

Translate every case in `test/models/recurring_todo_test.rb` and
`test/unit/recurring_todos/*` before writing the implementation, and check the result
against the golden file described in section 8.

### 3.4 Tags (`lib/is_taggable.rb`, `tag.rb`, `tagging.rb`)

Comma-separated tag list parsing, unique tag names, tags on todos and recurring
todos, and project `default_tags` applied on todo creation. Rails implements starring as
a reserved `starred` tag; the desktop app uses the `todos.starred` column instead, so
the tag code needs no special case.

### 3.5 Projects and contexts (`project.rb`, `context.rb`, `user.rb`)

- Project state machine active/hidden/completed with `completed_at`.
- Positional ordering per state (Rails uses `acts_as_list`); `order`, `alphabetize`,
  `actionize` (sort by number of active todos) collection actions.
- Review: `last_reviewed`, `needs_review?` using `preferences.review_period`;
  `stalled?` (no active todos), `blocked?` (only deferred/pending todos).
- Default context and default tags for new todos in the project.
- Contexts: active/hidden/closed; hidden contexts hide their todos from the home view.
- `convert_to_project` (`lib/project_from_todo.rb`): a todo becomes a project.
- Project notes (`notes` table), Markdown rendered.

### 3.6 Views over todos (`todos_controller.rb`, `lib/done_todos.rb`, `lib/staleness.rb`, `app/models/todos/*`)

Queries to express in SQL in `tracks-store`:

- Home: active, not-hidden todos grouped by context in context position order.
- Tickler: deferred and pending todos.
- Hidden: todos in hidden contexts/projects.
- Done: today / rest of week / rest of month buckets, in user zone and week-start
  preference; "all done" paginated.
- Tag view, with done-by-tag variants.
- Calendar (`todos/calendar.rb`): due today, tomorrow, this week, next week, this
  month, later.
- Staleness: days since creation for undue, incomplete todos vs `staleness_starts`
  (drives the three "stale" colour levels).
- Starred filter, context/project filters, deferred-todo check.

### 3.7 Search (`app/models/search/search_results.rb`)

Case-insensitive substring over todo description/notes, project name/description,
context name, note body, recurring todo description, tags. Use SQLite `LIKE` with
`COLLATE NOCASE` initially; FTS5 is an optional later upgrade.

### 3.8 Stats (`app/models/stats/*`, `stats_controller.rb`)

Totals, time-to-complete averages, done in last 30 days/12 months/all years,
running time of open actions, open-per-week, day-of-week and time-of-day histograms,
top contexts and projects, tag cloud. All are aggregations over `created_at` /
`completed_at`; port each `*_data` method as a store query returning plain vectors,
and render in the UI. The "show selected actions from chart" drill-down maps a chart
bucket back to a todo list.

### 3.9 User time and preferences (`lib/user_time.rb`, `preference.rb`)

"Today" is always computed in `preferences.time_zone`. Date format, title date
format, week start, `due_style`, `show_number_completed`, `verbose_action_descriptors`,
sidebar visibility toggles, locale, theme. Centralize in a `UserClock` type in core.

---

## 4. Features: keep, change, drop

| Rails feature | Desktop decision |
|---|---|
| Home / tickler / hidden / done / tag / context / project / calendar / review / stats / search / notes / recurring todos / preferences | **Keep**, as native screens |
| Add-new-item form (single and multi-line "create_multiple") | Keep |
| Drag-and-drop ordering of contexts and projects | Keep |
| Attachments on todos | Keep, stored on disk under the app data dir |
| Multi-user with login, signup, admin, OpenID | **Drop.** Single user, no login. The OS account protects the data; an app lock can be added later if wanted |
| Sessions, remember-me, token refresh | Drop |
| REST/XML API (`format.xml` on every controller) | Drop |
| RSS / Atom / plain-text / iCal feeds per view (`feedlist_controller.rb`) | **Change**: iCal file export of due items kept; RSS/Atom/text feeds dropped (nothing to serve them). Optionally write `.ics` to a user-chosen path on a schedule for calendar apps to watch |
| Mobile views (`*.m.erb`) | Drop; one responsive layout |
| Mailgun / Cloudmailin email-to-todo | Drop. Replace with a global "quick add" shortcut and OS URL-scheme handler (`tracks://add?description=...`) |
| OpenSearch plugin | Drop |
| Tolk translation editor | Drop; locales become static resource files |
| Data export: YAML backup, CSV actions, CSV notes, XML | **Change**: keep CSV actions and CSV notes. Drop YAML and XML; a native backup replaces them (section 6) |
| Data import: CSV with column mapping, YAML | **Drop** for v1. No Rails import of any kind. CSV import is a possible later feature |
| Themes (`preferences.theme`) | Keep as light/dark/system |
| Site config (`site.yml`: open signups, auth schemes, secure cookies, prototype) | Drop; irrelevant on desktop |

### Notes markup

Rails renders todo notes and project notes with RedCloth (Textile). With no existing
notes to preserve, the desktop app stores **Markdown** and renders it with `comrak`,
autolinks with `linkify`, and sanitizes with `ammonia`. No Textile support is needed.

---

## 5. Desktop UI

Layout follows the Rails app, which is a proven arrangement for GTD work:

- **Left sidebar**: active contexts, projects grouped by state (honouring the three
  sidebar visibility preferences), hidden/completed counts.
- **Top nav**: Home, Starred, Projects, Contexts, Tickler, Recurring, Notes, Review,
  Calendar, Done, Stats, Search, Preferences, Data (export and backup).
- **Main pane** per screen, with the inline edit form, add-form, and the per-todo
  controls (check, star, defer by 1/7 days, edit, delete, show notes, dependencies).

Desktop-specific additions worth doing in v1 because they are cheap:

- Global hotkey for quick add.
- System tray with today's due count.
- Native notifications for items becoming due or un-deferring today.
- Keyboard navigation of lists.
- Autosave; no "save" button for preferences.

Desktop-specific concerns:

- Single app data directory via the `directories` crate:
  `tracks.db`, `attachments/`, `backups/`.
- WAL journal mode; one connection, app-level mutex. No connection pool needed.

---

## 6. Seed data, backup and export

There is no migration path from the Rails application, by decision. What replaces the
import features:

### Seed data

- **Test seed.** Translate `test/fixtures/*.yml` into a Rust seed module in
  `tracks-store` that fills an in-memory database. The ported Rails tests assert against
  this data, so ids and states must match the fixtures.
- **Demo seed.** A generator that produces a few hundred todos across several projects
  and contexts, spread over about two years of created and completed dates, with
  dependencies, deferred items and recurring todos. It feeds the stats, calendar and done
  screens during development. A first-run "load sample data" option uses the same code.

### Backup and restore

- A backup is a copy of `tracks.db` taken with SQLite's online backup API
  (`rusqlite::backup`) plus the `attachments/` folder, written as one archive.
- Automatic backup before each schema migration and once daily, with a retention limit.
- Manual backup and restore from the Data screen. Restore validates the schema version
  and runs migrations if the backup is older.

### Export

- CSV of actions and CSV of notes, same columns as the Rails exports.
- iCal file of due items.

---

## 7. Internationalisation

Convert `config/locales/*.yml` (13 languages) to the chosen i18n crate's format with
a script; keys are flat enough that this is mechanical. Date formats in preferences
are strftime strings and continue to work with `jiff`/`chrono` formatting.

*As built (Phase 5):* a built-in lookup with generated locale files covers the shared
vocabulary only. Conversion turned out not to be mechanical: this UI's wording differs
from the Rails views, so most phrases need new keys and translations. See the Phase 5
decisions.

---

## 8. Testing

- Port `test/models/*` and `test/unit/*` first, as Rust unit tests against
  `tracks-core` and an in-memory SQLite store. Recurrence and state-machine tests are
  the highest value and are pure functions.
- Test data comes from the test seed in section 6, translated from
  `test/fixtures/*.yml`.
- Recurrence golden file: a small Ruby script run once against the Rails code
  (`rails runner`) emits, for each pattern and sub-mode, the generated dates over a fixed
  multi-year range. The output is checked into `tests/golden/` and the Rust engine must
  reproduce it exactly. This is the only use of the Rails app at build time.
- Backup round-trip test: back up a seeded database, restore into a fresh directory,
  compare every table.
- Rails `test/integration/*` and `test/controllers/*` map to UI tests; port the
  scenario list, not the code. Dioxus UI tests are thin; keep logic out of
  the UI so this matters less.
- CI: `cargo test`, `cargo clippy -D warnings`, builds on Linux/macOS/Windows.

---

## 9. Phases

Each phase ends with something runnable.

**Phase 0: Skeleton (small)** — done
*Model: Sonnet 5.5.*
Workspace, CI, `tracks-store` opens/creates `tracks.db`, migration 0001 creates the
schema in section 2, test seed module translated from the Rails fixtures.
Deliverable: CLI that creates a database, loads the seed, and lists todos per context.
Delivered as `tracks init | seed | list`; see `tracks-desktop/README.md`. Only the
first Rails fixture user's rows are seeded, with their original ids.

**Phase 1: Core domain (largest)** — done, except the golden comparison
*Model: Opus 5.5 at high/xhigh effort for state machines, dependencies, tags; Fable 5.2
for the recurrence engine; Sonnet 5.5 for bulk test translation.*
Todo/project/context/recurring state machines, dependencies, tags, recurrence
engine, staleness, done buckets, user clock, validation. Recurrence golden file
generated from Rails. All ported model tests and the golden comparison green.
Deliverable: CLI can add, complete, defer, block, tag, and generate recurring todos.
Delivered; see `tracks-desktop/README.md` for the commands. Open item: the golden file
could not be generated because the development machine has no Ruby and Docker was not
running. The generator (`tracks-desktop/tools/recurrence_golden.rb`) and the Rust check
(`crates/tracks-core/tests/golden.rs`, currently `#[ignore]`) are written but unrun.
Every Rails recurrence test with an explicit expected date is ported and passes.

Decisions made while porting, each marked in the code:

- **Kept Rails quirks.** A fixed day of the month that a short month lacks runs over
  into the next month (the "31st" of April is 1 May), as Ruby's `Time` does. This rests
  on reading the Ruby, and is the first thing the golden file should confirm. A weekly
  series with no previous todo starts from `start_from` even when that is in the past.
  A `staleness_starts` preference of 0 marks every todo as fully stale.
- **Fixed a Rails bug.** Removing a predecessor releases the todo when no *uncompleted*
  predecessor remains. Rails releases only when none of any kind remains, which strands
  a todo behind completed predecessors.
- **Went beyond Rails.** Deleting a project or context releases todos elsewhere that
  waited on the deleted todos. A tag is deleted when its last use goes, including when
  its todo is deleted.
- **Not carried over.** Reopening a completed todo never generates a recurring todo
  (Rails can, when the reopened todo lands in pending). Done buckets use the week-start
  preference where Rails hard-codes Monday.
- **Deferred to later phases.** Recurrence pattern wording ("every 2 weeks") is UI text
  and comes with i18n in Phase 4. Editing a todo's text, context, project and due date,
  editing a recurring todo, reordering, and starring recurring todos come with the
  queries and UI that need them.

**Phase 2: Queries, seed and backup** — done
*Model: Opus 5.5; Sonnet 5.5 for the demo seed generator and CSV export.*
Every view query in 3.6, search, stats aggregations, calendar; demo seed generator;
backup and restore; CSV and iCal export.
Deliverable: CLI loads the demo seed, runs every query, and a backup round-trips.
Delivered: `tracks demo | stats | done | calendar | review | search | hidden | tagged |
starred | export | backup | restore`.

Decisions made in this phase:

- **Statistics keep the Rails split.** Day, week and month buckets are counted on UTC
  dates, as Rails does; weekday and hour-of-day use the user's zone. Chart data comes
  back as plain numbers; labels and wording are UI work.
- **Calendar buckets are the Rails ones:** today or overdue, this week, next week, this
  month, later. The week ends according to the week-start preference.
- **Search** treats `%` and `_` literally. It ignores case for ASCII letters only,
  which is SQLite's behaviour; full Unicode case folding would need FTS5 or ICU.
- **CSV** drops the Rails "User ID" column and adds "Starred".
- **iCal** exports next actions as VTODO entries, with a due date where there is one,
  as the Rails feed did. It is not limited to due items.
- **Backup** is one SQLite file made with the online backup API. Restore checks that
  the file is an intact Tracks database of a schema version this build can read before
  changing anything, and the CLI saves the current contents first. A copy is also
  saved automatically before any schema upgrade. Attachment files join the backup when
  attachments are implemented; scheduled daily backups and retention are Phase 5.
- **Schema changed in place again** (a database identity marker). Databases made with
  an earlier phase's CLI should be recreated. From the first release on, schema changes
  go in new migrations.
- **Still deferred to Phase 3:** editing a todo's text, context, project and due date;
  editing recurring todos; reordering contexts and projects.

**Phase 3: UI, primary screens** (done)
*Model: Opus 5.5 for the shell, app state model and first screen; Sonnet 5.5 for the
remaining screens once the patterns exist.*
Shell, sidebar, Home, context, project, tickler, starred, tag views; add/edit todo;
star/check/defer/delete; project and context CRUD with ordering.
Deliverable: daily-usable GTD app.

Phase 3 decisions:

- **Dioxus 0.7, desktop renderer.** No router crate and no `dx` build step: the screen
  is one enum in a signal, and the stylesheet is compiled into the binary, so plain
  `cargo run -p tracks-app` works.
- **One signal holds the store.** Components that read it re-render after every write,
  so no screen keeps its own copy of the data and nothing needs manual refreshing.
- **Three layers under the components.** `view` loads each screen's content into plain
  values, `forms` holds what a submitted form does, `state` holds the shared state. The
  components stay thin, and the first two layers are tested without a window.
- **Testing.** Unit tests for forms and view models, tests that render every screen to
  HTML for both seed sets, and a script that clicks through the real window
  (`tests/ui/smoke.js`, run by hand because it needs a display).
- **Context and project fields are free text with suggestions**, as in Rails. A new
  name creates the context or project. The form is checked first, so a rejected form
  creates nothing.
- **Store additions:** `update_todo`, `rename_context`, `update_project`,
  `reorder_contexts`, `reorder_projects`, `alphabetize_projects`. The display
  preferences the UI reads were added to `Preferences`.
- **Ordering uses up and down buttons**, not drag and drop. Projects order within their
  state; contexts share one order across states, as in Rails.
- **Deletes confirm in place** instead of using a dialog.
- **Due labels** follow Rails wording up to a week out, then show the date.
- **Deferred todos return while the app is open**: checked at start-up and every minute.
- **Todo notes show as plain text** for now. Markdown rendering arrives with the Notes
  screen in Phase 4.
- **Linux needs the WebKitGTK development packages** to build. The README and the CI
  workflow list them.
- **Moved to Phase 4:** editing recurring todos, with the recurring editor.
- **Moved to Phase 5:** keyboard navigation of lists and drag-and-drop ordering.

**Phase 4: UI, remaining screens** (done)
*Model: Sonnet 5.5; Opus 5.5 for the recurring todo editor.*
Done views, Review, Calendar, Recurring todo editor (the recurrence form is the
hardest single form), Notes, Search, Stats with charts, Preferences, Data screen.

Phase 4 decisions:

- **Charts are SVG drawn in Rust, not Chart.js.** No JavaScript library to bundle, and
  the charts render in the HTML tests. This replaces the Chart.js row in section 1.
- **No two-scale charts.** Rails drew the cumulative percentage on a second axis of the
  time histograms. Here it is in the hover readout and the table view.
- **Pie charts became ranked bars** for contexts and projects.
- **Chart colours** are the first two slots of a published colour-blind-safe palette.
  They were not re-checked against this app's own surface colours.
- **Editing a recurring todo applies from the next todo it generates.** Todos already
  generated keep their text, dates and tags.
- **The recurrence form shares fields between periods:** one interval field, and one
  day-in-month group for monthly and yearly.
- **Recurrence wording is English only**, in `recurring_form::describe`. It moves to the
  i18n pass in Phase 5.
- **Notes are Markdown, sanitized after rendering** (`comrak`, then `ammonia`). Todo
  notes render the same way. Bare links become links.
- **Preferences save on change.** An invalid value is refused and nothing is saved.
  Not yet on the screen: title date format, due style, locale, theme.
- **Export and backup write to a folder you name**, under time-stamped file names, and
  never overwrite. There is no native file dialog yet; that is Phase 5.
- **Restore lists the backups it finds** beside the database and in the chosen folder,
  and also takes a typed path. The current contents are saved first.
- **Store additions:** `update_recurring_todo`, `update_preferences`.
- **Moved to Phase 5:** native file dialogs, the remaining preferences.

**Phase 5: Desktop polish and release** (done, with the gaps listed below)
*Model: Sonnet 5.5.*
Hotkey, tray, notifications, URL scheme, scheduled backups, installers (Dioxus' bundler via
`dx bundle`), code signing, auto-update decision, i18n pass,
docs.

Phase 5 decisions:

- **Settings live in the database**, in migration `0002_desktop_settings.sql`: daily
  backup and how many to keep, notifications, the quick-add key, keep-in-tray. This is
  the first migration after the initial one; a version 1 database is upgraded in place
  after a copy is saved.
- **Daily backup** is checked at start-up and once a minute: if today's file does not
  exist it is made. Files are
  `backups/daily-YYYY-MM-DD.db`, dated in the user's time zone. Only files with that
  name pattern are ever pruned. Default: on, keep 14.
- **One running copy per database.** A lock file beside the database marks it. A second
  start leaves its link in an inbox folder beside the database and exits; the first
  picks it up within a second and comes forward. No sockets and no extra crates.
- **`tracks:` links never change data.** A link opens a screen, or fills in the add
  form and waits for Enter. A link can come from any web page, so it must not be able
  to add or create anything by itself.
- **Link registration is Linux only**, through the package's desktop entry. macOS needs
  an application event the app does not handle, and Windows needs installer registry
  entries. A link on the command line works everywhere.
- **The window notices outside changes** by polling SQLite's `data_version` once a
  second, so changes from the CLI appear without a restart.
- **Tray:** the menu's first line says what is due, since Linux trays show no tooltip.
  If the desktop has no tray the app carries on without one, and keep-in-tray is
  ignored so a closed window cannot strand the app.
- **Quick-add key is off by default.** Claiming a system-wide key unasked is rude, and
  the underlying library only works on X11, not Wayland. The tray's Quick add and the
  `tracks:quick-add` link are the alternatives.
- **Notifications:** one a day for todos due today or overdue, and one when deferred
  todos return. Sent through `notify-rust`.
- **i18n is a small built-in lookup, not `rust-i18n` or `fluent`.** `locales/en.txt`
  lists the keys; `tools/locales.py` generates the other languages from the Rails
  files. This replaces section 7 and the i18n row in section 1.
- **i18n coverage is partial.** About 80 phrases are keyed: navigation, sidebar, due
  labels, common form words, preference labels, day and month names. Everything else,
  including recurrence wording, messages and the statistics screen, is English in every
  language. The Rails wording often does not fit this UI, so the rest needs keys and
  fresh translations, not conversion.
- **Eleven languages, not thirteen.** The Rails Swedish and Norwegian files are empty.
  Phrases Rails left in English are skipped. Hebrew is offered but the layout is not
  mirrored for right-to-left.
- **Theme** is light, dark, or follow the desktop. Chart colours follow it too.
- **Keyboard navigation** is a small script in the webview (`src/keys.js`); focus and
  selection are the browser's business. Keys are listed on the Preferences screen.
- **Vim** is list keys only (`j`/`k`, `gg`/`G`, `Ctrl+d`/`Ctrl+u`, `g` plus a letter for
  screens). Text fields are not modal. Instead `Ctrl+e` in a multi-line field opens the
  text with the `external_editor` command (migration 3, `src/external.rs`), so the user
  gets their real editor rather than an imitation of one.
- **Drag-and-drop ordering** for projects and contexts, beside the arrow buttons. The
  dragged row takes the place of the row it is dropped on.
- **File dialogs** use `rfd`, through the desktop portal on Linux. The typed path stays,
  which is what the scripted check uses.
- **Installers:** `Dioxus.toml` and a desktop-entry template. A `.deb` was built and
  inspected. `docs/PACKAGING.md` has the state of each package type.
- **Code signing: not set up.** It needs the publisher's certificates. Documented.
- **Auto-update: none.** The app makes no network connections, and that is worth
  keeping. Documented.

Not done in Phase 5:

- macOS and Windows: never built, bundled or run. The CI and release workflows have
  never run.
- `rpm` and AppImage packages: not tried. The `.deb` was not installed.
- The tray menu, notifications, the quick-add key and the file dialogs were not
  exercised by hand. The scripted run shows the tray is created without error.
- `tracks:` link registration on macOS and Windows.
- Translating the rest of the UI, and right-to-left layout.
- The recurrence golden comparison still needs Ruby.

---

## 10. Model assignments

Which Claude model to use for each piece of work when the port is done with Claude Code.
Prices are per 1M tokens, input / output, as of November 2026.

| Model | ID | Price | Role in this port |
|---|---|---|---|
| Fable 5.2 | `claude-fable-5-2` | $8 / $40 | Hard reasoning, subtle logic, review |
| Opus 5.5 | `claude-opus-5-5` | $4 / $20 | Default for implementation |
| Sonnet 5.5 | `claude-sonnet-5-5` | $2 / $10 | High-volume, well-specified code |
| Haiku 5.5 | `claude-haiku-5-5` | $0.10 / $0.50 | Mechanical transforms |

| Work item | Plan section | Model | Why |
|---|---|---|---|
| Architecture and crate boundaries | 1 | Fable 5.2 | Judgment-heavy; a wrong call is expensive |
| Schema design | 2 | Opus 5.5 | Cleaned-up schema; recurrence column renames must map correctly |
| Workspace, migration, test seed from Rails fixtures | 6, Phase 0 | Sonnet 5.5 | Mechanical translation |
| Todo/project/context state machines | 3.1, 3.5 | Opus 5.5 (high/xhigh) | Careful porting of explicit transitions and guards |
| Dependencies and blocking | 3.2 | Opus 5.5 (high/xhigh) | Cascading state changes, cycle prevention |
| Recurrence golden-file script (Ruby) | 8 | Opus 5.5 | Must exercise every pattern and sub-mode |
| Recurrence engine | 3.3 | Fable 5.2 | Calendar edge cases; must detect divergence from Ruby behaviour |
| Tags, user clock, preferences | 3.4, 3.9 | Opus 5.5 | Routine, but the clock underpins every date query |
| Porting Rails tests to Rust | 8 | Sonnet 5.5, Opus 5.5 to triage failures | Bulk translation; a failure may be the port or the test |
| View queries, search, stats | 3.6-3.8 | Opus 5.5 | Scope-to-SQL is routine; time-zone bucketing is not |
| Backup and restore | 6 | Opus 5.5 | User data safety; restore across schema versions |
| Demo seed generator, CSV and iCal export | 6 | Sonnet 5.5 | Well specified, low risk |
| App shell, state model, first screen | 5, Phase 3 | Opus 5.5 | Sets the patterns every other screen copies |
| Remaining screens | 5, Phases 3-4 | Sonnet 5.5 | Volume work against established patterns |
| Recurring todo editor form | Phase 4 | Opus 5.5 | Hardest single form |
| Locale conversion | 7 | A script; Haiku 5.5 if a model is used | Purely mechanical |
| Packaging, tray, hotkeys, installers | Phase 5 | Sonnet 5.5 | Documentation-following |
| Review before merging each phase | all | Fable 5.2 for core/store, Opus 5.5 for UI | Domain bugs are the costly ones |

**Simpler alternative.** Run everything on Opus 5.5, tuning effort per task (medium for
UI, xhigh for domain logic), and escalate only the recurrence engine and the phase
reviews to Fable 5.2. One model keeps one prompt cache and captures most of the value.

**Mechanics.** `/model` switches the session model. Subagents accept a model override,
so a Fable or Opus session can fan out Sonnet subagents for screen building.

---

## 11. Risks and open questions

- **Recurrence edge cases.** The Rails implementation has years of bug fixes
  (month-end rollovers, work-day skipping, "last weekday of month"). The Rails tests are
  ported and pass, but the golden comparison is still to run: it needs Ruby. Until then
  the month-overflow behaviour is the least certain part of the port.
- **Time zones.** Rails relies on `Time.zone` being set per request. Every "today"
  in the Rust code must go through `UserClock`; grep for `Utc::now()` in review.
- **Webview availability.** Dioxus needs WebView2 on Windows (ships with
  Windows 11, installable on 10) and WebKitGTK on Linux. Document the requirement.
- **No path from Rails Tracks.** Deliberate. Existing Rails users cannot migrate, and
  the schema changes in section 2 (no `user_id`, renamed recurrence columns, starred as
  a column, split tag tables) mean an importer written later has real mapping work to
  do. Revisit only if that audience appears.
- **Schema drift from the Ruby source.** The renames make the port less of a
  line-by-line translation. The mapping table in section 2 and the golden file are the
  guards.
- **Sync.** Out of scope. The SQLite file in a synced folder is unsafe with WAL and
  concurrent opens. Say so in the docs; a proper sync design is a separate project.
- **Feature parity vs. restraint.** The Rails app has accreted features (mobile views,
  feeds, SMS context, OpenID). The drop list in section 4 is deliberate; revisit it
  before Phase 3.
