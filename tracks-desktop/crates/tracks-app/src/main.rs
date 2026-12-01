//! Entry points: the desktop window, or the Android app.

#[cfg(not(target_os = "android"))]
fn main() -> anyhow::Result<()> {
    desktop::main()
}

#[cfg(target_os = "android")]
fn main() {
    android::main();
}

#[cfg(not(target_os = "android"))]
mod desktop {
    use std::path::PathBuf;

    use anyhow::{Context as _, Result};
    use clap::Parser;
    use dioxus::desktop::{Config, LogicalSize, WindowBuilder, icon_from_memory};
    use directories::ProjectDirs;
    use jiff::Timestamp;
    use tracks_app::{App, Desktop, ICON_PNG, Route, links};
    use tracks_store::Store;

    #[derive(Parser)]
    #[command(name = "tracks-desktop", version, about = "Tracks: a GTD task manager")]
    struct Cli {
        /// Database file. Defaults to tracks.db in the user data directory,
        /// which the `tracks` command-line tool shares.
        #[arg(long, value_name = "FILE")]
        db: Option<PathBuf>,
        /// Fill a new, empty database with generated demo data.
        #[arg(long)]
        demo: bool,
        /// A tracks: link to open, such as tracks:tickler or
        /// tracks:add?description=Call%20the%20plumber
        #[arg(value_name = "LINK")]
        link: Option<String>,
    }

    fn default_db_path() -> Result<PathBuf> {
        let dirs = ProjectDirs::from("", "", "tracks-desktop")
            .context("could not determine a data directory; pass --db")?;
        Ok(dirs.data_dir().join("tracks.db"))
    }

    fn db_path(cli: &Cli) -> Result<PathBuf> {
        let path = match &cli.db {
            Some(path) => path.clone(),
            None => default_db_path()?,
        };
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        Ok(path)
    }

    fn open(cli: &Cli, path: &PathBuf) -> Result<Store> {
        let mut store =
            Store::open(path).with_context(|| format!("could not open {}", path.display()))?;
        let now = Timestamp::now();
        if cli.demo && store.is_empty()? {
            store.load_demo_seed(now)?;
        }
        store.activate_ready_todos(now)?;
        Ok(store)
    }

    pub fn main() -> Result<()> {
        let cli = Cli::parse();
        if let Some(link) = &cli.link {
            // Refuse a bad link before anything opens.
            links::parse(link)?;
        }
        let path = db_path(&cli)?;

        // One copy of the app per database. A second start hands its link to the
        // first, which also comes to the front, and exits.
        let Some(_lock) = links::claim(&path)? else {
            links::send(&path, cli.link.as_deref().unwrap_or("tracks:"))?;
            return Ok(());
        };

        let store = open(&cli, &path)?;
        // A scripted smoke test runs without showing a window or notifications.
        let scripted = cfg!(debug_assertions) && std::env::var_os("TRACKS_UI_SCRIPT").is_some();
        tracks_app::install(store, Route::Home);
        tracks_app::set_db_path(path);
        tracks_app::enable_desktop(Desktop {
            notifications: !scripted,
            link: cli.link,
        });
        let window = WindowBuilder::new()
            .with_title("Tracks")
            .with_inner_size(LogicalSize::new(1180.0, 820.0))
            .with_visible(!scripted);
        let mut config = Config::new()
            .with_window(window)
            // The tray's menu has its own "Show Tracks".
            .with_tray_icon_show_window_on_click(true)
            // Windows otherwise swallows the drags that reorder lists.
            .with_disable_drag_drop_handler(cfg!(windows));
        if let Ok(icon) = icon_from_memory(ICON_PNG) {
            config = config.with_icon(icon);
        }
        dioxus::LaunchBuilder::desktop()
            .with_cfg(config)
            .launch(App);
        Ok(())
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::path::PathBuf;

    use anyhow::{Context as _, Result, bail};
    use jiff::Timestamp;
    use tracks_app::{App, Desktop, Route};
    use tracks_store::Store;

    /// The app's private files folder, `/data/user/<user>/<package>/files`.
    ///
    /// Android's own API for this is reached through JNI, which needs unsafe
    /// code. The layout is fixed, and the package name and the user are in
    /// `/proc/self`: the first word of the command line is the package (with
    /// `:process` after it for a secondary process), and the Android user is
    /// the uid divided by 100000.
    fn files_dir() -> Result<PathBuf> {
        let cmdline = std::fs::read("/proc/self/cmdline").context("reading /proc/self/cmdline")?;
        let first = cmdline.split(|&b| b == 0).next().unwrap_or_default();
        let first = String::from_utf8_lossy(first);
        let package = first.split(':').next().unwrap_or_default().trim();
        if package.is_empty() || package.contains('/') {
            bail!("cannot tell the app's package name from {first:?}");
        }
        let status =
            std::fs::read_to_string("/proc/self/status").context("reading /proc/self/status")?;
        let uid: u32 = status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|uid| uid.parse().ok())
            .context("cannot read the app's uid")?;
        let app_dir = PathBuf::from(format!("/data/user/{}/{package}", uid / 100_000));
        if !app_dir.is_dir() {
            bail!("the app's folder {} does not exist", app_dir.display());
        }
        Ok(app_dir.join("files"))
    }

    fn open() -> Result<(Store, PathBuf)> {
        let dir = files_dir()?;
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let path = dir.join("tracks.db");
        let mut store =
            Store::open(&path).with_context(|| format!("opening {}", path.display()))?;
        store.activate_ready_todos(Timestamp::now())?;
        Ok((store, path))
    }

    pub fn main() {
        // Nothing can be shown without the data; the reason goes to logcat.
        let (store, path) = open().unwrap_or_else(|error| panic!("Tracks cannot start: {error:#}"));
        tracks_app::install(store, Route::Home);
        tracks_app::set_db_path(path);
        tracks_app::enable_desktop(Desktop {
            notifications: false,
            link: None,
        });
        dioxus::launch(App);
    }
}
