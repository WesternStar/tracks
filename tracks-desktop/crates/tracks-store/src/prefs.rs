//! The single preferences row.

use jiff::civil::Weekday;
use rusqlite::Connection;
use tracks_core::UserClock;

use crate::{Result, Store, StoreError};

/// How a due date within the coming week is worded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DueStyle {
    /// "Due in 3 days".
    #[default]
    InDays,
    /// "Due on Thursday".
    OnWeekday,
}

/// Light or dark colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    /// Follow the desktop's setting.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn as_str(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    /// Anything unrecognised follows the desktop.
    pub fn parse(text: &str) -> Theme {
        match text {
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => Theme::System,
        }
    }
}

/// Every preference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    /// IANA zone name.
    pub time_zone: String,
    pub week_starts: Weekday,
    /// Days after which an active project is due for review.
    pub review_period: u32,
    /// Days after which an undated todo starts to look stale.
    pub staleness_starts: i64,
    /// strftime pattern for dates.
    pub date_format: String,
    /// strftime pattern for today's date in the window heading.
    pub title_date_format: String,
    pub due_style: DueStyle,
    /// Language code, such as `de`. `None` is English.
    pub locale: Option<String>,
    pub theme: Theme,
    /// How many recently completed todos a list shows.
    pub show_number_completed: u32,
    pub show_completed_projects_in_sidebar: bool,
    pub show_hidden_projects_in_sidebar: bool,
    pub show_hidden_contexts_in_sidebar: bool,
    /// Back up once a day while the app is open.
    pub backup_daily: bool,
    /// How many daily backups to keep.
    pub backup_keep: u32,
    /// Desktop notifications for todos due today.
    pub notify_due: bool,
    /// System-wide key combination for quick add. Empty means none.
    pub quick_add_hotkey: String,
    /// Closing the window leaves the app running in the tray.
    pub keep_in_tray: bool,
    /// Command that opens a multi-line field in the user's editor, such as
    /// `gvim -f`. Empty means none.
    pub external_editor: String,
}

const COLUMNS: &str = "time_zone, week_starts, review_period, staleness_starts, date_format,
    title_date_format, due_style, locale, theme, show_number_completed,
    show_completed_projects_in_sidebar, show_hidden_projects_in_sidebar,
    show_hidden_contexts_in_sidebar, backup_daily, backup_keep, notify_due, quick_add_hotkey,
    keep_in_tray, external_editor";

pub(crate) fn load_preferences(conn: &Connection) -> Result<Preferences> {
    let (week_starts, mut prefs) = conn.query_row(
        &format!("SELECT {COLUMNS} FROM preferences WHERE id = 1"),
        [],
        |row| {
            Ok((
                row.get::<_, i8>(1)?,
                Preferences {
                    time_zone: row.get(0)?,
                    week_starts: Weekday::Sunday,
                    review_period: row.get(2)?,
                    staleness_starts: row.get(3)?,
                    date_format: row.get(4)?,
                    title_date_format: row.get(5)?,
                    due_style: if row.get::<_, i64>(6)? == 1 {
                        DueStyle::OnWeekday
                    } else {
                        DueStyle::InDays
                    },
                    locale: row
                        .get::<_, Option<String>>(7)?
                        .filter(|code| !code.is_empty()),
                    theme: Theme::parse(&row.get::<_, Option<String>>(8)?.unwrap_or_default()),
                    show_number_completed: row.get(9)?,
                    show_completed_projects_in_sidebar: row.get(10)?,
                    show_hidden_projects_in_sidebar: row.get(11)?,
                    show_hidden_contexts_in_sidebar: row.get(12)?,
                    backup_daily: row.get(13)?,
                    backup_keep: row.get(14)?,
                    notify_due: row.get(15)?,
                    quick_add_hotkey: row.get(16)?,
                    keep_in_tray: row.get(17)?,
                    external_editor: row.get(18)?,
                },
            ))
        },
    )?;
    prefs.week_starts = Weekday::from_sunday_zero_offset(week_starts)
        .map_err(|e| StoreError::invalid("preferences", "week_starts", 1, e))?;
    Ok(prefs)
}

pub(crate) fn load_clock(conn: &Connection) -> Result<UserClock> {
    let zone: String = conn.query_row(
        "SELECT time_zone FROM preferences WHERE id = 1",
        [],
        |row| row.get(0),
    )?;
    UserClock::from_zone_name(&zone)
        .map_err(|e| StoreError::invalid("preferences", "time_zone", 1, e))
}

impl Store {
    pub fn preferences(&self) -> Result<Preferences> {
        load_preferences(&self.conn)
    }

    /// The clock for the user's time zone preference.
    pub fn clock(&self) -> Result<UserClock> {
        load_clock(&self.conn)
    }

    /// Save every preference in `prefs`. Nothing is saved if any value is
    /// unusable: an unknown time zone, a date format that cannot format a
    /// date, a review period of zero, or no backups kept.
    pub fn update_preferences(&mut self, prefs: &Preferences) -> Result<()> {
        let bad = |column, reason: String| StoreError::invalid("preferences", column, 1, reason);
        UserClock::from_zone_name(&prefs.time_zone).map_err(|e| bad("time_zone", e.to_string()))?;
        let sample = jiff::civil::date(2026, 1, 31);
        for (column, format) in [
            ("date_format", &prefs.date_format),
            ("title_date_format", &prefs.title_date_format),
        ] {
            match jiff::fmt::strtime::format(format, sample) {
                Ok(text) if !text.trim().is_empty() => {}
                Ok(_) => return Err(bad(column, "the format is empty".into())),
                Err(e) => return Err(bad(column, e.to_string())),
            }
        }
        if prefs.review_period == 0 {
            return Err(bad("review_period", "must be at least 1 day".into()));
        }
        if prefs.staleness_starts < 0 {
            return Err(bad("staleness_starts", "cannot be negative".into()));
        }
        if prefs.backup_keep == 0 {
            return Err(bad("backup_keep", "keep at least 1 backup".into()));
        }
        self.conn.execute(
            "UPDATE preferences
                SET time_zone = ?1, week_starts = ?2, review_period = ?3, staleness_starts = ?4,
                    date_format = ?5, title_date_format = ?6, due_style = ?7, locale = ?8,
                    theme = ?9, show_number_completed = ?10,
                    show_completed_projects_in_sidebar = ?11,
                    show_hidden_projects_in_sidebar = ?12, show_hidden_contexts_in_sidebar = ?13,
                    backup_daily = ?14, backup_keep = ?15, notify_due = ?16,
                    quick_add_hotkey = ?17, keep_in_tray = ?18, external_editor = ?19
              WHERE id = 1",
            rusqlite::params![
                prefs.time_zone,
                prefs.week_starts.to_sunday_zero_offset(),
                prefs.review_period,
                prefs.staleness_starts,
                prefs.date_format,
                prefs.title_date_format,
                i64::from(prefs.due_style == DueStyle::OnWeekday),
                prefs.locale.as_deref().filter(|code| !code.is_empty()),
                (prefs.theme != Theme::System).then(|| prefs.theme.as_str()),
                prefs.show_number_completed,
                prefs.show_completed_projects_in_sidebar,
                prefs.show_hidden_projects_in_sidebar,
                prefs.show_hidden_contexts_in_sidebar,
                prefs.backup_daily,
                prefs.backup_keep,
                prefs.notify_due,
                prefs.quick_add_hotkey.trim(),
                prefs.keep_in_tray,
                prefs.external_editor.trim(),
            ],
        )?;
        Ok(())
    }

    /// Change the time zone preference. The name must be a known IANA zone.
    pub fn set_time_zone(&mut self, name: &str) -> Result<()> {
        UserClock::from_zone_name(name)
            .map_err(|e| StoreError::invalid("preferences", "time_zone", 1, e))?;
        self.conn
            .execute("UPDATE preferences SET time_zone = ?1 WHERE id = 1", [name])?;
        Ok(())
    }
}
