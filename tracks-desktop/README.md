# Tracks Desktop

A single-user desktop port of Tracks, in Rust with SQLite. The plan is in
[`../RUST_DESKTOP_PLAN.md`](../RUST_DESKTOP_PLAN.md). All five phases are in place:
the schema, the domain logic (state machines, dependencies, tags, recurrence), the view
queries, statistics, export, backup, a command-line front end, the desktop app with
every screen, and the desktop integration and packaging.

- [`docs/USER_GUIDE.md`](docs/USER_GUIDE.md): how to use the app.
- [`docs/PACKAGING.md`](docs/PACKAGING.md): building installers, signing, updates.
- [`../SYNC_PLAN.md`](../SYNC_PLAN.md): sync between devices through Google Drive, and
  the Android port.

## Layout

| Crate | Purpose |
|---|---|
| `crates/tracks-core` | Domain types. No I/O, no clock access. |
| `crates/tracks-store` | SQLite: schema migration, queries, seed data. |
| `crates/tracks-sync` | Sync between devices: an Automerge document beside the database, carried by Google Drive or a folder. |
| `crates/tracks-cli` | The `tracks` binary, a command-line front end to the same database. |
| `crates/tracks-app` | The `tracks-desktop` binary: the Dioxus desktop UI. |

The schema is in `crates/tracks-store/migrations/`. Schema changes go in a new numbered
file there, never in an existing one.

## Build and test

The toolchain is pinned in `rust-toolchain.toml`. SQLite is compiled in. The desktop
UI uses the system webview, which macOS and Windows provide. On Linux install its
development packages first (Debian and Ubuntu names):

```sh
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
  libjavascriptcoregtk-4.1-dev libxdo-dev
```

To work on everything but the UI without those packages, add
`--exclude tracks-app` to the workspace commands below.

```sh
cargo test
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

## Run the desktop app

```sh
cargo run -p tracks-app                                  # your own database
cargo run -p tracks-app -- --db /tmp/demo.db --demo      # a scratch one with demo data
```

Without `--db` the app and the command-line tool share one database in the per-user
data directory. `--demo` fills a database only if it is empty.

What the app does today:

- **Home**: next actions by context, recently completed, and counts of what is deferred
  or hidden.
- **Context, project and tag screens**: next actions, deferred or waiting, recently
  completed.
- **Tickler** and **Starred**.
- **Todos**: add, edit, complete and reopen, star, defer by a day or a week, delete,
  make one wait on another, turn one into a project. Typing a new context or project
  name in a form creates it.
- **Projects and contexts**: add, rename and edit, change state, reorder, delete.
- **Recurring todos**: add, edit, stop and restart, delete. Daily, weekly, monthly and
  yearly patterns, with a start date and an end by count or date.
- **Notes**: Markdown notes on projects, shown on the project screen and together on
  the Notes screen.
- **Done, Calendar and Review**: completed todos by period with a paged archive, open
  todos by due date, and projects due for review, stalled or blocked.
- **Search** across todos, projects, notes, contexts and tags.
- **Statistics**: headline figures, ten charts, rankings and tag clouds. Each chart has
  a hover readout and a table view. Selecting a bar of a running-time chart lists its
  todos.
- **Preferences**: saved as you change them. Includes language and light or dark theme.
- **Keyboard**: `j`/`k` to move through todos, then `x`, `s`, `e`, `d`, `1`, `7`; `n` for
  a new todo and `/` to search. `gg`/`G`, `Ctrl+d`/`Ctrl+u`, and `g` plus a letter to
  change screen. `Ctrl+e` in a multi-line field opens it in your own editor. Drag projects and contexts to reorder them.
- **Desktop**: a tray icon showing what is due, a daily notification, an optional
  system-wide quick-add key, a daily backup with a retention limit, and one window per
  database. Changes made by the command-line tool show up within a second.
- **Links**: `tracks-desktop tracks:tickler` opens a screen, and
  `tracks:add?description=...` opens the add form filled in. See the user guide.
- **Data**: export todos and notes as CSV and next actions as iCalendar, back up, and
  restore. A restore saves the current contents to `backups/` beside the database first.

### Scripted UI check

`crates/tracks-app/tests/ui/smoke.js` clicks through the real window, checking the page
after each step. It covers todos, projects and contexts, then recurring todos, notes,
search, calendar, review, done, statistics, preferences, a backup followed by a
restore, keyboard navigation, the editor command, drag-and-drop ordering, theme and language. Exports and backups it makes go in the folder that holds the database. A debug build runs it when
`TRACKS_UI_SCRIPT` is set, without showing the window, and exits when it finishes:

```sh
cargo build -p tracks-app
rm -f /tmp/smoke.db*
TRACKS_UI_SCRIPT=crates/tracks-app/tests/ui/smoke.js \
  target/debug/tracks-desktop --db /tmp/smoke.db --demo
```

The last line printed is `PASSED: N ok, 0 failed`. It is not part of `cargo test`
because it needs a display. Use a scratch database in a scratch folder: the script changes data and preferences.

`tests/ui/links.js` checks that a second start of the app hands its link to the first.
Run the app with it as above, then within twenty seconds start the app twice more on
the same database, with `tracks:tickler` and then with
`'tracks:add?description=From+a+link&context=errand&tags=linked'`.

The tray, notifications and the quick-add key talk to the desktop and have no automated
check. A scripted run creates the tray icon but sends no notifications.

`TRACKS_RENDER_DIR=/some/dir cargo test -p tracks-app write_screens` writes the main
screens as HTML files, for looking at layout in a browser.

## Sync

Devices sync through a hidden app folder in the user's Google Drive. How it works,
and why, is in [`../SYNC_PLAN.md`](../SYNC_PLAN.md).

Google sign-in needs an OAuth client of the "Desktop app" type from the Google Cloud
console (steps in the plan). Give it to a build, or at run time, as
`TRACKS_GOOGLE_CLIENT_ID` and `TRACKS_GOOGLE_CLIENT_SECRET`. Without one, the app says
it cannot sync and the command line asks for `--folder`.

Without Google, two copies can sync through any shared folder:

```sh
tracks --db /tmp/a.db sync --folder /tmp/shared
tracks --db /tmp/b.db sync --folder /tmp/shared
TRACKS_SYNC_FOLDER=/tmp/shared target/debug/tracks-desktop --db /tmp/c.db
```

`crates/tracks-app/tests/ui/sync.js` checks sync in the real window: sync a todo
"From the phone" into a folder with the command line, run the app on a new database
with `TRACKS_SYNC_FOLDER` set to that folder and the script as `TRACKS_UI_SCRIPT`, then
sync the command line again and look for "From the desktop".

## Android

The same app runs on Android: the same crates, the same UI in the system webview,
with the desktop-only parts (tray, system-wide key, file dialogs, notifications,
exports to a chosen folder) left out and a phone layout below 700px wide. The data is
in the app's private folder; sync is how it reaches other devices.

Needs the Android SDK and NDK, Java 17 and `dx` 0.7.10 (`cargo install
dioxus-cli@0.7.10 --locked`). `tools/android.sh` runs `dx` with the right Java and
finds the SDK in `~/Android/Sdk`:

```sh
tools/android.sh build --android --device      # debug APK for the running emulator or phone
adb install -r target/dx/tracks-desktop/debug/android/app/app/build/outputs/apk/debug/app-debug.apk
```

The package is `app.tracks.desktop`, from `identifier` in
`crates/tracks-app/Dioxus.toml`.

Google Drive sign-in on Android uses the phone's own Google accounts, not the
desktop's browser sign-in. `crates/tracks-app/android/MainActivity.kt` (named in
`Dioxus.toml`) gives the page a `TracksGoogle` object that asks Google Play services
for a Drive token. Google recognises the app by package name and signing certificate,
so the Cloud project needs an Android OAuth client with both; the debug key's SHA-1 is
printed by `apksigner verify --print-certs` on the APK.

Debug builds take a UI script the way the desktop does, from `ui-script.js` beside the
database instead of an environment variable, and print to logcat. A sync folder can be
set the same way, in `sync/folder`. `crates/tracks-app/tests/ui/android-sync.js` is
the Android sync check:

```sh
P=app.tracks.desktop F=/data/user/0/$P/files
adb shell run-as $P mkdir -p files/shared files/sync
# copy another device's tracks-*.automerge into files/shared, then:
adb shell run-as $P sh -c "'echo $F/shared > files/sync/folder'"
adb shell run-as $P sh -c "'cat > files/ui-script.js'" < crates/tracks-app/tests/ui/android-sync.js
adb shell am start -n $P/dev.dioxus.main.MainActivity
adb logcat -s RustStdoutStderr        # ends with PASSED: 7 ok, 0 failed
```

## Try the command line

```sh
alias t='cargo run -q -p tracks-cli -- --db /tmp/tracks.db'
t init                                   # create the database
t seed                                   # load the test seed
t list                                   # active todos by context
t add "Buy flux capacitor" -c errand -p "Build a working time machine" --tags parts
t add "Install it" -p "Build a working time machine"   # context from the project
t block 21 --on 20                       # 21 waits until 20 is done
t tickler                                # deferred and blocked todos
t done 20                                # completes 20 and unblocks 21
t defer 21 3                             # hide for 3 days
t tag 21 "lab, delorean"
t show 21
t recur "Charge the batteries" -c lab --weekly " m w f "   # also generates the first todo
t done 22                                # generates the next in the series
```

With two years of generated history, to see the views and statistics:

```sh
alias d='cargo run -q -p tracks-cli -- --db /tmp/demo.db'
d demo                                   # 420 todos, 12 projects, 3 recurring series
d stats                                  # totals and charts
d done                                   # completed today, this week, this month
d done --all --page 2
d calendar                               # open todos by due date
d review                                 # projects needing review, stalled, blocked
d search plumber
d hidden; d tagged urgent; d starred
d export todos -o todos.csv              # also: notes, ical
d backup /tmp/demo-backup.db
d restore /tmp/demo-backup.db            # saves the current contents first
```

`t --help` lists every command. Without `--db`, the database lives in the per-user
data directory (`~/.local/share/tracks-desktop/tracks.db` on Linux).

## Where the logic lives

| Rails source | Here |
|---|---|
| `app/models/todo.rb` state machine | `tracks-core/src/todo.rs` |
| `app/models/recurring_todos/*`, `lib/todo_from_recurring_todo.rb` | `tracks-core/src/recurrence.rs`, `tracks-store/src/recurring.rs` |
| `app/models/project.rb`, `context.rb` | `tracks-core/src/project.rs`, `context.rs` |
| `lib/is_taggable.rb`, `tag.rb` | `tracks-core/src/tags.rs`, `tracks-store/src/tags.rs` |
| `lib/staleness.rb`, `lib/done_todos.rb`, `lib/user_time.rb` | `tracks-core/src/staleness.rs`, `done.rs`, `clock.rs` |
| Dependency handling, `check_for_next_todo` | `tracks-store/src/todos.rs`, `recurring.rs` |
| `app/models/stats/*` | `tracks-core/src/stats.rs`, `tracks-store/src/stats.rs` |
| `app/models/todos/calendar.rb` | `tracks-core/src/calendar.rs` |
| View queries in the controllers, `search_results.rb` | `tracks-store/src/queries.rs` |
| `DataController` CSV exports, `index.ics.erb` | `tracks-store/src/export.rs` |

New here, with no Rails counterpart: `tracks-store/src/backup.rs` (backup and restore)
and `demo.rs` (generated demo data).

The Rails model tests are ported next to the code they cover. Places where the port
deliberately keeps an odd Rails behaviour are marked "Rails quirk" in the source.

## Translations and the icon

`crates/tracks-app/locales/en.txt` lists every phrase the app looks up. The other
languages are generated from the Rails locale files:

```sh
python3 tools/locales.py     # needs PyYAML
python3 tools/icon.py        # redraws crates/tracks-app/icons/
```

To translate a phrase, give it a key in `en.txt`, use `t("key")` in the UI, and map the
key to a Rails key in `tools/locales.py`. A test checks that every key used exists.
Most of the UI is not keyed yet and shows in English in every language.

## Recurrence golden file

`tools/recurrence_golden.rb` records what the Rails recurrence code produces for a few
thousand cases, and `crates/tracks-core/tests/golden.rs` checks the Rust engine against
it. Neither has been run yet, because generating the file needs a working Rails
environment. The header of the script has the commands.

## Seed data

There are two seeds. Both load only into an empty database.

`Store::load_demo_seed` generates a believable two years of history for trying the
views and statistics. The same moment always generates the same data.


`Store::load_test_seed` loads the first user's rows from the Rails fixtures in
`../test/fixtures/`, keeping their ids so ported Rails tests can refer to the
same rows. It only loads into an empty database. See the module comment in
`crates/tracks-store/src/seed.rs` for what differs from the fixtures.
