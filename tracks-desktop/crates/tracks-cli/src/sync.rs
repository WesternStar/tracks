//! `tracks sync`: sync with other devices.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use clap::{Args, Subcommand};
use jiff::Timestamp;
use tracks_store::Store;
use tracks_sync::google::{Account, DriveRemote, GoogleClient, SignIn};
use tracks_sync::{DirRemote, Remote, Syncer};

#[derive(Args)]
pub struct SyncArgs {
    #[command(subcommand)]
    action: Option<SyncAction>,
    /// Sync through this folder (shared with Syncthing, a network drive…)
    /// instead of Google Drive.
    #[arg(long, value_name = "DIR", global = true)]
    folder: Option<PathBuf>,
}

#[derive(Subcommand)]
enum SyncAction {
    /// Connect this device to your Google Drive.
    Login,
    /// Disconnect this device from Google Drive. Your data stays on this
    /// device and in Drive.
    Logout,
    /// Show this device's sync settings without syncing.
    Status,
}

fn google_client() -> Result<GoogleClient> {
    GoogleClient::from_env().context(
        "this build has no Google OAuth client: set TRACKS_GOOGLE_CLIENT_ID and \
         TRACKS_GOOGLE_CLIENT_SECRET (see SYNC_PLAN.md), or use --folder",
    )
}

pub fn run(args: SyncArgs, store: &mut Store, db_path: &Path, now: Timestamp) -> Result<()> {
    let dir = tracks_sync::folder_beside(db_path);
    match args.action {
        Some(SyncAction::Login) => {
            let client = google_client()?;
            let sign_in = SignIn::start(&client)?;
            println!("Opening your browser to sign in to Google. If it does not open, visit:");
            println!("\n  {}\n", sign_in.url());
            let _ = webbrowser::open(sign_in.url());
            let account = sign_in.finish(
                &client,
                Duration::from_secs(5 * 60),
                &AtomicBool::new(false),
            )?;
            account.save(&dir)?;
            match account.email.as_str() {
                "" => println!("Connected to Google Drive."),
                email => println!("Connected to Google Drive as {email}."),
            }
            println!("Run `tracks sync` to sync now.");
        }
        Some(SyncAction::Logout) => {
            Account::forget(&dir)?;
            println!("This device is no longer connected to Google Drive.");
        }
        Some(SyncAction::Status) => {
            let syncer = Syncer::open(&dir)?;
            println!("Device:      {}", syncer.device());
            println!("Sync folder: {}", dir.display());
            match Account::load(&dir)? {
                Some(account) if account.email.is_empty() => println!("Google:      connected"),
                Some(account) => println!("Google:      connected as {}", account.email),
                None => println!("Google:      not connected (run `tracks sync login`)"),
            }
        }
        None => {
            let mut remote: Box<dyn Remote> = match &args.folder {
                Some(folder) => Box::new(DirRemote::new(folder)),
                None => {
                    let Some(account) = Account::load(&dir)? else {
                        bail!("not connected to Google Drive; run `tracks sync login` first");
                    };
                    Box::new(DriveRemote::new(google_client()?, account))
                }
            };
            let mut syncer = Syncer::open(&dir)?;
            let report = syncer.sync(store, remote.as_mut(), now)?;
            for (name, reason) in &report.skipped {
                eprintln!("Skipped {name}: {reason}");
            }
            println!(
                "Synced: {} from other devices, {}, {}.",
                report.downloaded,
                if report.changed {
                    "changes applied here"
                } else {
                    "nothing changed here"
                },
                if report.uploaded {
                    "this device's changes sent"
                } else {
                    "nothing to send"
                }
            );
        }
    }
    Ok(())
}
