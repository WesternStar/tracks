# Using Tracks

Tracks is a GTD task manager for your computer and your Android phone. Everything is
kept in one file on each device. Nothing is sent anywhere unless you turn on sync, which
keeps a copy in your own Google Drive (see "Sync with your phone and other computers").

## The idea

- A **todo** is one physical next action.
- A **context** is where or with what you can do it: `@phone`, `@errand`, `@office`.
  Every todo has one.
- A **project** is an outcome that takes more than one todo. A todo may belong to one.
- **Home** lists what you can do now, by context.

## Todos

Type in the form at the top of Home and press Enter. A context or project name you have
not used before is created. "Notes, tags and dates" opens the other fields.

- **Due** is the deadline. The label turns more urgent as it nears.
- **Show from** hides the todo until that day. It waits in the **Tickler** and returns
  to Home by itself. `+1d` and `+7d` on a row push it back.
- **Waiting on another todo:** edit a todo and choose what it waits on. It moves to the
  Tickler until that one is done.
- **Star** what matters today; **Starred** lists them.
- **Recurring** todos make the next one when you complete the current one. Editing a
  series changes the todos it makes from then on.

## Keyboard

With no field selected:

| Key | Does |
|---|---|
| `j` or `↓`, `k` or `↑` | Next and previous todo |
| `gg`, `G` | First and last todo |
| `Ctrl+d`, `Ctrl+u` | Ten down, ten up |
| `x` or `Space` | Done, or not done |
| `s` | Star |
| `e` or `Enter` | Edit. `Esc` cancels |
| `d` | Delete, after asking |
| `1`, `7` | Defer by a day or a week |
| `n` | New todo |
| `/` | Search |
| `g` then a letter | Go to a screen: `h` Home, `s` Starred, `p` Projects, `c` Contexts, `t` Tickler, `r` Recurring, `d` Done, `n` Notes |
| `Esc` | Leave a field, or clear the selection |

### Your own editor

`Ctrl+e` in a notes field, or any other multi-line field, opens its text in your editor.
Set the command in Preferences, under Keyboard. The text comes back when the command
ends, so the command must wait until the file is closed:

- `gvim -f`
- `kitty -e nvim`, or the same with another terminal
- `code --wait`

The file name is added at the end of the command, or put where you write `{}`. The field
is locked while the editor is open. If the command fails, the text is left as it was.

## Projects and contexts

Drag a row to reorder, or use the arrows. Projects can be hidden or completed; contexts
can be hidden. A hidden project or context keeps its todos off Home.

**Review** lists projects you have not looked at for a while, projects with no next
action, and projects where everything is waiting.

## Looking back and ahead

**Calendar** shows open todos by due date. **Done** shows what you finished.
**Stats** has totals and charts; each chart has a table view. **Search** looks through
todos, projects, notes, contexts and tags.

## Your data

The **Data** screen shows where the file is.

- **Daily backup.** While the app is open it saves one backup a day to the `backups`
  folder beside your data and keeps the newest 14. Change this in Preferences.
- **Back up now** writes a backup to a folder you choose. Keep some on another disk.
- **Restore** replaces everything with a backup. What was there is saved first.
- **Export** writes todos or notes as CSV, or next actions as an iCalendar file.

Do not put the data file itself in a folder that syncs between computers (Dropbox,
OneDrive and the like). Use Tracks' own sync, below.

### Sync with your phone and other computers

On the **Data** screen, **Connect Google Drive** opens your browser to sign in to
Google. Do the same on each device with the same Google account. After that, Tracks
syncs on its own: when it starts, a few seconds after each change, and every few
minutes. **Sync now** syncs straight away.

- Tracks keeps its copy in a hidden folder in your Drive. It cannot see your other
  files, and the folder does not appear in Drive's file list.
- Each device works offline and catches up next time it syncs. Changes made on two
  devices at once are merged: one device's new title and the other's new due date are
  both kept. If both changed the same thing, one of the two wins.
- A deleted todo stays deleted even if it was edited elsewhere at the same time.
- A context or project created with the same name on two devices becomes one.
- Preferences about your todos (time zone, date format, review period and the like)
  sync. The theme and the desktop extras below are set per device.
- Restoring a backup on one device restores it on all of them.
- **Disconnect** stops this device syncing. Your todos stay on the device and in Drive.
  To remove Tracks' access to Drive altogether, use your Google account's security
  settings.
- Attachments do not sync yet.

## Desktop extras

- **Tray icon.** Its menu shows how many todos are due and has Show, Quick add and
  Quit. With "Keep running in the tray" on, closing the window only hides it.
- **Notifications.** Once a day, what is due today or overdue; and todos that have just
  come back from the Tickler. Turn off in Preferences.
- **Quick-add key.** Set a combination such as `Ctrl+Alt+A` in Preferences. From any
  program it brings Tracks forward with the add form ready. It does not work under
  Wayland, where programs cannot claim system-wide keys this way; use the tray's Quick
  add, or bind a desktop shortcut to `tracks-desktop tracks:quick-add`.
- **One window.** Starting Tracks again brings the running one forward.
- **Language and theme** are in Preferences. Navigation, due labels, common form words
  and day and month names are translated; the rest is in English.

## Links

Other programs can open Tracks at a screen, or with a todo ready to add:

```
tracks:home   tracks:tickler   tracks:calendar   tracks:review   tracks:stats
tracks:project/Kitchen%20refit
tracks:context/phone
tracks:tag/urgent
tracks:search?q=plumber
tracks:quick-add
tracks:add?description=Call%20the%20plumber&context=phone&due=2026-12-01&tags=house
```

An `add` link fills in the form and waits for you to press Enter. A link never changes
your data by itself.

From a terminal: `tracks-desktop tracks:tickler`. Packages for Linux register the link
type, so links in other programs work too.

## The command line

The `tracks` command works on the same data, and the window picks up its changes within
a second. `tracks --help` lists what it can do.

Project notes work from there too, which suits notes taken while reading:

```
tracks note add "Kitchen refit"            # opens $VISUAL or $EDITOR
tracks note add "Kitchen refit" "Tiles: ask about grout colour"
some-command | tracks note add "Kitchen refit"
tracks note list "Kitchen refit" --full
tracks note edit 12                        # or: tracks note edit 12 --append "more"
tracks note show 12
tracks note rm 12
```

`tracks add-project` takes `--context` and `--tags` for the project's new todos, and
`--description`.
