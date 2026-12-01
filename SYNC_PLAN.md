# Tracks: sync between desktop and Android through Google Drive

Status: phases 1–4 done (desktop and command line sync through Google Drive or a
folder); phase 5, Android: the app runs and syncs through a folder; Google
sign-in on Android not done. Companion to `RUST_DESKTOP_PLAN.md`, which left
sync out of scope.

| Phase | State |
|---|---|
| 1. Sync-ready store | Done. Migration 0004, `tracks_store::sync`, tests in `tracks-store/tests/sync.rs`. |
| 2. Sync engine | Done. `crates/tracks-sync`; two- and three-device tests in `tests/two_devices.rs`. |
| 3. Google Drive | Done against a fake of Google's endpoints (`tests/drive.rs`). **Not yet tried against real Google**: needs the OAuth client below. |
| 4. Desktop integration | Done. Data screen "Sync" card, background worker, `tracks sync`. Checked in the real window through a folder (`tests/ui/sync.js`). |
| 5. Android | The app builds, runs on the emulator with a phone layout, and syncs both ways with the desktop through a folder (`tests/ui/android-sync.js`). Google sign-in uses Android's own (Google Identity Services, through `crates/tracks-app/android/MainActivity.kt`); checked as far as Google's account chooser, not yet through to a synced account. Not done: notifications, release signing. Not yet run on a real phone. |

## Goal

The same Tracks data on a desktop computer and an Android phone, edited offline on
either and merged when they next sync, with Google Drive carrying the data. No
server of our own.

## Decisions

| Question | Decision | Why |
|---|---|---|
| Merge model | Automerge (CRDT), crate `automerge` | Field-level merging of concurrent edits, deletes and history without writing merge logic ourselves. Pure Rust, so it builds for Android. |
| Source of truth for queries | SQLite stays; the Automerge document sits beside it | Every view, filter and stat is SQL in `tracks-store`. Rewriting them over a CRDT would be most of the app. |
| Transport | Google Drive REST API, `appDataFolder` space, scope `drive.appdata` | Hidden, app-private folder: the user cannot break it by moving files, and the scope grants access to nothing else in their Drive. Linux has no Drive client and Android Drive does not mirror folders, so the app talks to the API itself. |
| File layout in Drive | One file per device, `tracks-<device-id>.automerge`, holding that device's whole merged document | Devices never write the same file, so there are no write races or Drive conflict copies. Any one file is a full copy of the data. |
| Auth on desktop | OAuth 2.0 for installed apps: browser + loopback redirect + PKCE | Google's supported flow for desktop apps. |
| Auth on Android | Google's Android authorization API (`AuthorizationClient`), in a custom `MainActivity.kt` that the page calls through a JavaScript interface; tokens reach the sync worker through `TokenBridge` and `DriveRemote`'s `TokenSource` | Google does not support the loopback flow for Android clients. Going through the page keeps JNI, and with it unsafe code, out of the Rust. |
| Attachments | Not synced in v1 | They are files on disk; only the rows would sync, pointing at bytes the other device lacks. Revisit with a second Drive file per attachment. |
| Device-only settings | Not synced | Hotkey, tray, external editor, backups, notifications, and theme belong to the device. |

## Data model changes (tracks-store, migration 0004)

- `uid TEXT` on `contexts`, `projects`, `recurring_todos`, `todos`, `notes`, unique
  index, filled for existing rows with random 128-bit hex. An `AFTER INSERT` trigger
  gives new rows a uid, so no existing insert needs to change. Integer ids stay as the
  local key, so the UI, links and attachments are untouched.
- Tags are identified by name (case-insensitive), as they already are to the user.
  Tag rows are derived from what uses them, matching the existing rule that an unused
  tag is deleted.
- `sync_state (key, value)`: the Automerge heads that SQLite last matched, plus
  bookkeeping (device id, last upload).

## The Automerge document

```
root
├─ contexts         { <uid>: { name, position, state, created_at, updated_at } }
├─ projects         { <uid>: { name, …, default_context: <uid>|null } }
├─ recurring_todos  { <uid>: { context: <uid>, project: <uid>|null, … } }
├─ todos            { <uid>: { context, project, recurring_todo, description, … } }
├─ notes            { <uid>: { project, body, … } }
├─ todo_tags        { "<todo uid>/<tag lower>": { todo, tag } }
├─ recurring_todo_tags  (same shape)
├─ dependencies     { "<pred uid>/<succ uid>": { predecessor, successor } }
└─ preferences      { main: { date_format, time_zone, week_starts, … } }
```

Every device starts from the same genesis change (fixed actor, fixed time), which
creates the tables and the preferences object. Without it, two devices creating
`root.todos` independently would conflict and one whole table would be lost.

Values are scalars; references between rows are uids. A delete removes the key.

## One sync, step by step

1. **Local changes into the document.** Read SQLite as a snapshot (uid → fields).
   Read the document as it was at the heads SQLite last matched. The difference is
   exactly what the user changed locally since the last sync; write it as one change.
   This needs no change to any existing write path in the store.
2. **Pull.** List the files in `appDataFolder`; download the other devices' files
   whose checksum changed since we last saw them; merge each into the document.
3. **Repair.** The merged state can break rules that SQLite enforces. Fix them
   deterministically, in the document, so every device reaches the same result:
   - a todo, note or recurring todo whose required parent (context, project) was
     deleted elsewhere is deleted, as the local cascade would have done;
   - optional references to a deleted row are cleared;
   - tag and dependency links to deleted todos are dropped;
   - two contexts, or two projects, with the same name (both devices created
     "@home") are merged into the older one, and references are moved;
   - two active todos from the same recurring series with the same dates (both
     devices completed the previous one) are reduced to one.
4. **Save the document locally** (atomic rename) *before* touching SQLite.
5. **Apply to SQLite** in one transaction: insert, update, then delete rows to match
   the document, keeping existing integer ids; record the new heads. If the app dies
   between 4 and 5, step 1 of the next sync still diffs against the recorded heads,
   so nothing is lost or misread as a local delete.
6. **Push.** If the heads changed since the last upload, upload the document as this
   device's file.

## Crates

- `tracks-store`: migration 0004; `sync` module with `Snapshot` export and apply. All
  SQL stays here.
- `tracks-sync` (new): document schema, genesis, diff/write, repair, the sync loop,
  a `Remote` trait with `DirRemote` (a local folder: tests, and Syncthing users) and
  `DriveRemote` (feature `drive`, on by default), OAuth with PKCE, token storage.
- `tracks-app`: a Sync card on the Data screen (connect, disconnect, sync now, last
  sync, errors); a worker thread with its own connection syncs at start, five seconds
  after the data changes, every five minutes, and on request; views refresh after a
  sync that changed data. `TRACKS_SYNC_FOLDER` syncs through a folder instead.
- `tracks-cli`: `tracks sync` for scripting and debugging.

## Phases

1. **Sync-ready store.** Migration, snapshot export and apply, tests that a
   snapshot round-trips and that apply keeps ids.
2. **Sync engine.** `tracks-sync` with `DirRemote`; tests that simulate two devices:
   concurrent edits to different fields, edit vs delete, same-name contexts, duplicate
   recurring instances, crash between save and apply, first sync of two non-empty
   devices.
3. **Google Drive.** OAuth (loopback + PKCE), token refresh and storage, Drive
   list/download/upload. Needs a Google Cloud OAuth client (below).
4. **Desktop integration.** Preferences UI, automatic sync, CLI command.
5. **Android.** Install SDK/NDK and `dx`; gate the desktop-only crates
   (`global-hotkey`, `rfd`, `notify-rust`, tray, `ui/desktop.rs`) behind
   `cfg(not(target_os = "android"))`; touch layout; Android authorization through JNI;
   sync on resume and on a WorkManager schedule.

## What the user has to set up (once)

In the Google Cloud console (console.cloud.google.com). Menu names drift; the
"Google Auth Platform" pages were called "OAuth consent screen" before 2025.

1. **Project.** Create one, for example "Tracks". Every OAuth client Tracks uses,
   desktop and Android, must be in this one project: the hidden app folder in Drive
   belongs to the project, and clients in different projects see different folders.
2. **Drive API.** APIs & Services → Library → "Google Drive API" → Enable.
3. **Google Auth Platform → Branding.** App name (shown on Google's consent page)
   and your email as support and developer contact.
4. **Audience.** User type **External** (a personal Gmail account cannot choose
   Internal). Then **Publish app** so the status is "In production". In "Testing"
   Google expires each sign-in after 7 days. `drive.appdata` is a non-sensitive
   scope, so publishing needs no Google review; the consent page may show an
   "unverified app" notice until the app is verified, which is harmless for your own
   use.
5. **Data Access → Add or remove scopes.** Add
   `https://www.googleapis.com/auth/drive.appdata` (shown as "See, create, and delete
   its own configuration data in your Google Drive"). Nothing else.
6. **Clients → Create client → Application type "Desktop app".** Copy the client
   id and client secret. No redirect URIs to set: desktop clients accept the loopback
   address Tracks listens on. For an installed app the "secret" is not confidential;
   Google says so, and PKCE is what protects the sign-in.
7. **Use it.** Either at run time:

   ```sh
   export TRACKS_GOOGLE_CLIENT_ID=….apps.googleusercontent.com
   export TRACKS_GOOGLE_CLIENT_SECRET=GOCSPX-…
   tracks sync login     # browser opens; approve
   tracks sync           # first sync
   ```

   or compiled in, by having the same two variables set when building (the release
   workflow reads them from repository secrets of the same names).
8. **Android, later:** in the same project, Clients → Create client → "Android", with
   the app's package name and the SHA-1 of the signing certificate (one client for
   the debug key, one for the release key).

## Known limits

- Concurrent edits to the same text field keep one version, not a merge of both.
  (Automerge can merge text; worth doing for todo notes later.)
- The document keeps its full history and grows over the years. Expected to stay in
  the low megabytes for one person's todos.
- Sync is per Google account; no sharing between users.
- Merging can break a rule the store keeps (a todo active while it still waits on an
  open todo, for example). The repair step fixes the cases listed above; others are
  left as they merge, valid for the schema but possibly odd until the next edit.
- A device that is reinstalled gets a new device id. Its old file stays in Drive and
  is harmless, but nothing cleans it up yet.
