//! Sync with the user's other devices, on a thread of its own.
//!
//! The worker has its own connection to the database. A sync takes SQLite's
//! write lock for the few milliseconds it reads and changes the data, so it
//! never interleaves with an edit made in the window, and the window notices
//! the change as it notices edits from the command-line tool.
//!
//! It syncs at start, a few seconds after the data changes (the window's
//! writes come from another connection, so they show in this connection's
//! `data_version`), every few minutes to pick up other devices' changes, and
//! when asked.

use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use tracks_store::Store;
use tracks_sync::google::{
    Account, DriveRemote, Endpoints, GoogleClient, SignIn, TokenSource, fetch_email,
};
use tracks_sync::{DirRemote, SyncError, Syncer};

/// How long to wait after an edit before syncing it, so a burst of edits goes
/// in one sync.
const SETTLE: Duration = Duration::from_secs(5);
/// How often to look for other devices' changes.
const PERIOD: Duration = Duration::from_secs(5 * 60);
/// How often the worker looks at its inbox and the database.
const TICK: Duration = Duration::from_secs(2);
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long a sync waits for the phone's Google sign-in to hand over a token.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
/// Android hands out tokens that last an hour; ask again well before that.
const TOKEN_LIFETIME: Duration = Duration::from_secs(45 * 60);

/// Hands Google access tokens from the window to the sync worker, on Android,
/// where they come from the system's Google sign-in through the page (see
/// `android/MainActivity.kt`) rather than from a refresh token.
///
/// The worker asks with [`TokenBridge::ask`] and waits; the window takes the
/// request with [`TokenBridge::take_request`], asks Android, and passes the
/// answer to [`TokenBridge::answer`].
#[derive(Default)]
pub struct TokenBridge {
    state: Mutex<BridgeState>,
    wake: Condvar,
}

#[derive(Default)]
struct BridgeState {
    /// A request the window has not picked up: whether it may show screens.
    request: Option<bool>,
    reply: Option<Result<String, String>>,
}

impl TokenBridge {
    /// Ask for a token and wait for it, giving up at `timeout` or when
    /// `cancel` is set. `interactive` lets Android show the account chooser and
    /// consent screen.
    pub fn ask(
        &self,
        interactive: bool,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock().expect("lock");
        state.reply = None;
        state.request = Some(interactive);
        loop {
            if let Some(reply) = state.reply.take() {
                return reply;
            }
            let now = Instant::now();
            if now >= deadline || cancel.load(Ordering::Relaxed) {
                state.request = None;
                return Err(if now >= deadline {
                    "the phone's Google sign-in did not answer".into()
                } else {
                    "cancelled".into()
                });
            }
            let wait = (deadline - now).min(Duration::from_millis(250));
            state = self.wake.wait_timeout(state, wait).expect("lock").0;
        }
    }

    /// The window's side: a request waiting to be passed to Android.
    pub fn take_request(&self) -> Option<bool> {
        self.state.lock().expect("lock").request.take()
    }

    /// The window's side: Android's answer.
    pub fn answer(&self, reply: Result<String, String>) {
        self.state.lock().expect("lock").reply = Some(reply);
        self.wake.notify_all();
    }
}

/// Tokens for [`DriveRemote`] from the [`TokenBridge`], asked for silently.
struct BridgeTokens(Arc<TokenBridge>);

impl TokenSource for BridgeTokens {
    fn access_token(&mut self) -> tracks_sync::Result<(String, Duration)> {
        match self.0.ask(false, TOKEN_TIMEOUT, &AtomicBool::new(false)) {
            Ok(token) => Ok((token, TOKEN_LIFETIME)),
            Err(reason) if reason == "signed out" => Err(SyncError::NotSignedIn),
            Err(reason) => Err(SyncError::Remote(format!("Google sign-in: {reason}"))),
        }
    }
}

/// How this device signs in to Google.
#[derive(Clone)]
enum Google {
    /// A browser sign-in and a refresh token, with the app's OAuth client.
    Desktop(GoogleClient),
    /// Android's own Google sign-in, through the page.
    Phone(Arc<TokenBridge>),
}

/// On a phone the account lives in Android; this file only records that the
/// user connected, and as whom.
const PHONE_ACCOUNT_FILE: &str = "google-android";

fn phone_account(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(PHONE_ACCOUNT_FILE)).ok()
}

fn forget_accounts(dir: &Path) {
    let _ = Account::forget(dir);
    let _ = std::fs::remove_file(dir.join(PHONE_ACCOUNT_FILE));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Sync cannot work in this build or for this database.
    Unavailable(String),
    /// Not connected to an account.
    SignedOut,
    /// Waiting for the user to finish signing in in the browser.
    SigningIn {
        url: String,
    },
    Idle,
    Syncing,
    /// The last sync failed; the next one will try again.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatus {
    pub phase: Phase,
    /// The Google account, when known.
    pub email: String,
    /// Set instead of an account when syncing through a folder.
    pub folder: Option<PathBuf>,
    pub last_sync: Option<Timestamp>,
    /// Something to tell the user once, such as why they were signed out.
    pub message: Option<String>,
    /// Goes up each time a sync changes the data here.
    pub changes: u64,
}

impl SyncStatus {
    fn new(phase: Phase) -> Self {
        Self {
            phase,
            email: String::new(),
            folder: None,
            last_sync: None,
            message: None,
            changes: 0,
        }
    }

    pub fn connected(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Syncing | Phase::Failed(_))
    }
}

enum Command {
    SyncNow,
    SignIn,
    SignOut,
}

/// The window's side of the worker.
pub struct SyncHandle {
    commands: Sender<Command>,
    status: Arc<Mutex<SyncStatus>>,
    cancel_sign_in: Arc<AtomicBool>,
    bridge: Arc<TokenBridge>,
}

impl SyncHandle {
    /// Start the worker for the database at `db_path`.
    pub fn start(db_path: PathBuf) -> SyncHandle {
        let (commands, inbox) = channel();
        let status = Arc::new(Mutex::new(SyncStatus::new(Phase::SignedOut)));
        let cancel_sign_in = Arc::new(AtomicBool::new(false));
        let bridge = Arc::new(TokenBridge::default());
        let worker = Worker {
            db_path,
            inbox,
            status: status.clone(),
            cancel_sign_in: cancel_sign_in.clone(),
            bridge: bridge.clone(),
        };
        std::thread::Builder::new()
            .name("tracks-sync".into())
            .spawn(move || worker.run())
            .expect("the system can start a thread");
        SyncHandle {
            commands,
            status,
            cancel_sign_in,
            bridge,
        }
    }

    /// Where the window picks up and answers requests for Google tokens.
    pub fn bridge(&self) -> &TokenBridge {
        &self.bridge
    }

    pub fn status(&self) -> SyncStatus {
        self.status
            .lock()
            .expect("the sync worker never panics holding the lock")
            .clone()
    }

    pub fn sync_now(&self) {
        let _ = self.commands.send(Command::SyncNow);
    }

    pub fn sign_in(&self) {
        self.cancel_sign_in.store(false, Ordering::Relaxed);
        let _ = self.commands.send(Command::SignIn);
    }

    pub fn cancel_sign_in(&self) {
        self.cancel_sign_in.store(true, Ordering::Relaxed);
    }

    pub fn sign_out(&self) {
        let _ = self.commands.send(Command::SignOut);
    }

    /// Clear the one-time message once it has been shown and dismissed.
    pub fn dismiss_message(&self) {
        self.status.lock().expect("lock").message = None;
    }
}

struct Worker {
    db_path: PathBuf,
    inbox: Receiver<Command>,
    status: Arc<Mutex<SyncStatus>>,
    cancel_sign_in: Arc<AtomicBool>,
    bridge: Arc<TokenBridge>,
}

/// Where this device syncs to.
enum Target {
    Folder(PathBuf),
    Drive(Box<DriveRemote>),
}

impl Worker {
    fn update(&self, change: impl FnOnce(&mut SyncStatus)) {
        change(&mut self.status.lock().expect("lock"));
    }

    fn set_phase(&self, phase: Phase) {
        self.update(|s| s.phase = phase);
    }

    fn run(self) {
        let dir = tracks_sync::folder_beside(&self.db_path);
        let opened = Store::open(&self.db_path)
            .map_err(|e| e.to_string())
            .and_then(|store| Ok((store, Syncer::open(&dir).map_err(|e| e.to_string())?)));
        let (mut store, mut syncer) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                self.set_phase(Phase::Unavailable(error));
                return;
            }
        };

        // A folder wins over Google Drive: for testing, and for anyone
        // syncing with Syncthing or a network drive. It is named in the
        // environment, or, where there is none to set (Android), in a file
        // called `folder` in the sync folder.
        let folder = std::env::var_os("TRACKS_SYNC_FOLDER")
            .map(PathBuf::from)
            .or_else(|| {
                std::fs::read_to_string(dir.join("folder"))
                    .ok()
                    .map(|text| PathBuf::from(text.trim()))
            })
            .filter(|p| !p.as_os_str().is_empty());
        let google = if crate::ui::ON_PHONE {
            Some(Google::Phone(self.bridge.clone()))
        } else {
            GoogleClient::from_env().map(Google::Desktop)
        };
        let mut target = match (&folder, &google) {
            (Some(folder), _) => {
                self.update(|s| s.folder = Some(folder.clone()));
                Some(Target::Folder(folder.clone()))
            }
            (None, None) => {
                self.set_phase(Phase::Unavailable(
                    "This copy of Tracks was built without a Google sign-in, so it cannot sync."
                        .into(),
                ));
                None
            }
            (None, Some(Google::Desktop(client))) => match Account::load(&dir) {
                Ok(Some(account)) => {
                    self.update(|s| s.email = account.email.clone());
                    Some(Target::Drive(Box::new(DriveRemote::new(
                        client.clone(),
                        account,
                    ))))
                }
                _ => None,
            },
            (None, Some(Google::Phone(bridge))) => phone_account(&dir).map(|email| {
                self.update(|s| s.email = email);
                Target::Drive(Box::new(phone_drive(bridge.clone())))
            }),
        };
        if target.is_some() {
            self.set_phase(Phase::Idle);
        }

        let mut due = target.is_some().then(Instant::now);
        let mut seen_version = store.data_version().unwrap_or_default();
        let mut next_look = Instant::now() + PERIOD;
        loop {
            let wait = due.map_or(TICK, |at| {
                at.saturating_duration_since(Instant::now()).min(TICK)
            });
            match self.inbox.recv_timeout(wait) {
                Ok(Command::SyncNow) => due = Some(Instant::now()),
                Ok(Command::SignIn) => {
                    if let (Some(google), None) = (&google, &folder)
                        && let Some(drive) = self.sign_in(google, &dir)
                    {
                        target = Some(Target::Drive(Box::new(drive)));
                        due = Some(Instant::now());
                    }
                }
                Ok(Command::SignOut) => {
                    if folder.is_none() {
                        forget_accounts(&dir);
                        target = None;
                        due = None;
                        self.update(|s| {
                            s.phase = Phase::SignedOut;
                            s.email.clear();
                        });
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let Some(remote) = target.as_mut() else {
                continue;
            };

            let now = Instant::now();
            let version = store.data_version().unwrap_or(seen_version);
            if version != seen_version {
                seen_version = version;
                let soon = now + SETTLE;
                due = Some(due.map_or(soon, |at| at.min(soon)));
            }
            if now >= next_look {
                due = Some(now);
            }
            if due.is_none_or(|at| at > now) {
                continue;
            }
            due = None;
            next_look = now + PERIOD;

            self.set_phase(Phase::Syncing);
            let result = match remote {
                Target::Folder(folder) => syncer.sync(
                    &mut store,
                    &mut DirRemote::new(folder.clone()),
                    Timestamp::now(),
                ),
                Target::Drive(drive) => syncer.sync(&mut store, drive.as_mut(), Timestamp::now()),
            };
            match result {
                Ok(report) => self.update(|s| {
                    s.phase = Phase::Idle;
                    s.last_sync = Some(Timestamp::now());
                    if report.changed {
                        s.changes += 1;
                    }
                    if !report.skipped.is_empty() {
                        let names: Vec<&str> =
                            report.skipped.iter().map(|(n, _)| n.as_str()).collect();
                        s.message = Some(format!(
                            "Some sync files could not be read and were left out: {}",
                            names.join(", ")
                        ));
                    }
                }),
                Err(SyncError::NotSignedIn) => {
                    forget_accounts(&dir);
                    target = None;
                    self.update(|s| {
                        s.phase = Phase::SignedOut;
                        s.email.clear();
                        s.message = Some(
                            "Tracks can no longer reach your Google Drive (the access was \
                             removed or has expired). Connect again to keep syncing."
                                .into(),
                        );
                    });
                }
                Err(error) => self.set_phase(Phase::Failed(error.to_string())),
            }
        }
    }

    /// Connect to Google Drive: the browser sign-in on a desktop, Android's
    /// own on a phone. Blocks until the user finishes, cancels or gives up.
    fn sign_in(&self, google: &Google, dir: &Path) -> Option<DriveRemote> {
        let previous = self.status.lock().expect("lock").phase.clone();
        let result = match google {
            Google::Desktop(client) => SignIn::start(client).and_then(|sign_in| {
                self.set_phase(Phase::SigningIn {
                    url: sign_in.url().to_owned(),
                });
                let _ = webbrowser::open(sign_in.url());
                let account = sign_in.finish(client, SIGN_IN_TIMEOUT, &self.cancel_sign_in)?;
                account.save(dir)?;
                let email = account.email.clone();
                Ok((DriveRemote::new(client.clone(), account), email))
            }),
            Google::Phone(bridge) => {
                self.set_phase(Phase::SigningIn { url: String::new() });
                bridge
                    .ask(true, SIGN_IN_TIMEOUT, &self.cancel_sign_in)
                    .map_err(SyncError::Remote)
                    .and_then(|token| {
                        let email = fetch_email(&Endpoints::default(), &token).unwrap_or_default();
                        std::fs::write(dir.join(PHONE_ACCOUNT_FILE), &email).map_err(|e| {
                            SyncError::Remote(format!("saving the Google account: {e}"))
                        })?;
                        Ok((phone_drive(bridge.clone()), email))
                    })
            }
        };
        match result {
            Ok((drive, email)) => {
                self.update(|s| {
                    s.phase = Phase::Idle;
                    s.email = email;
                    s.message = None;
                });
                Some(drive)
            }
            Err(error) => {
                let cancelled = self.cancel_sign_in.load(Ordering::Relaxed);
                self.update(|s| {
                    s.phase = previous;
                    s.message = (!cancelled).then(|| format!("Could not connect: {error}"));
                });
                None
            }
        }
    }
}

fn phone_drive(bridge: Arc<TokenBridge>) -> DriveRemote {
    DriveRemote::with_tokens(Endpoints::default(), Box::new(BridgeTokens(bridge)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_request_waits_for_the_window() {
        let bridge = Arc::new(TokenBridge::default());
        let window = {
            let bridge = bridge.clone();
            std::thread::spawn(move || {
                loop {
                    if let Some(interactive) = bridge.take_request() {
                        assert!(!interactive);
                        bridge.answer(Ok("token-1".into()));
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        };
        let token = bridge.ask(false, Duration::from_secs(5), &AtomicBool::new(false));
        window.join().unwrap();
        assert_eq!(token, Ok("token-1".into()));
    }

    #[test]
    fn an_unanswered_request_times_out_and_is_withdrawn() {
        let bridge = TokenBridge::default();
        let token = bridge.ask(false, Duration::from_millis(50), &AtomicBool::new(false));
        assert!(token.is_err());
        assert_eq!(bridge.take_request(), None);
    }

    #[test]
    fn a_signed_out_phone_reads_as_not_signed_in() {
        let bridge = Arc::new(TokenBridge::default());
        let answering = bridge.clone();
        let window = std::thread::spawn(move || {
            while answering.take_request().is_none() {
                std::thread::sleep(Duration::from_millis(5));
            }
            answering.answer(Err("signed out".into()));
        });
        let result = BridgeTokens(bridge).access_token();
        window.join().unwrap();
        assert!(matches!(result, Err(SyncError::NotSignedIn)));
    }
}
