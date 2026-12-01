//! Translated phrases.
//!
//! `locales/en.txt` lists every key with the app's English wording. The other
//! files are generated from the Rails locale files by `tools/locales.py` and
//! cover the shared vocabulary: navigation, the sidebar, due labels, common
//! form words, and day and month names. Anything a language lacks, and every
//! phrase that has no key yet, shows in English.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

use jiff::civil::Date;

/// The languages on offer: code, and the language's own name.
pub const LOCALES: [(&str, &str); 11] = [
    ("en", "English"),
    ("cs", "Čeština"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fi", "Suomi"),
    ("fr", "Français"),
    ("he", "עברית"),
    ("nl", "Nederlands"),
    ("ru", "Русский"),
    ("tr", "Türkçe"),
    ("zh-TW", "繁體中文"),
];

const SOURCES: [&str; 11] = [
    include_str!("../locales/en.txt"),
    include_str!("../locales/cs.txt"),
    include_str!("../locales/de.txt"),
    include_str!("../locales/es.txt"),
    include_str!("../locales/fi.txt"),
    include_str!("../locales/fr.txt"),
    include_str!("../locales/he.txt"),
    include_str!("../locales/nl.txt"),
    include_str!("../locales/ru.txt"),
    include_str!("../locales/tr.txt"),
    include_str!("../locales/zh-TW.txt"),
];

type Catalog = HashMap<&'static str, &'static str>;

fn parse(source: &'static str) -> Catalog {
    source
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, text)| (key.trim(), text.trim()))
        .collect()
}

fn catalogs() -> &'static [Catalog] {
    static CATALOGS: OnceLock<Vec<Catalog>> = OnceLock::new();
    CATALOGS.get_or_init(|| SOURCES.into_iter().map(parse).collect())
}

thread_local! {
    // Index into LOCALES. Per thread, so tests can run side by side.
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// Choose the language for this thread. `None` or an unknown code is English.
pub fn set_locale(code: Option<&str>) {
    let index = code
        .and_then(|code| LOCALES.iter().position(|(known, _)| *known == code))
        .unwrap_or(0);
    CURRENT.with(|current| current.set(index));
}

/// The code of the language in use.
pub fn locale() -> &'static str {
    LOCALES[CURRENT.with(Cell::get)].0
}

/// Every key the app can look up.
pub fn keys() -> Vec<&'static str> {
    let mut keys: Vec<_> = catalogs()[0].keys().copied().collect();
    keys.sort_unstable();
    keys
}

/// The phrase for `key` in the current language, or in English, or the key
/// itself if it is not a key at all.
pub fn t(key: &'static str) -> &'static str {
    let catalogs = catalogs();
    catalogs[CURRENT.with(Cell::get)]
        .get(key)
        .or_else(|| catalogs[0].get(key))
        .copied()
        .unwrap_or(key)
}

/// A phrase with its `%{name}` placeholders filled in.
pub fn tf(key: &'static str, values: &[(&str, &str)]) -> String {
    let mut text = t(key).to_owned();
    for (name, value) in values {
        text = text.replace(&format!("%{{{name}}}"), value);
    }
    text
}

/// Sunday is 0.
pub fn weekday_names() -> [&'static str; 7] {
    [
        "day.0", "day.1", "day.2", "day.3", "day.4", "day.5", "day.6",
    ]
    .map(t)
}

/// January first.
pub fn month_names() -> [&'static str; 12] {
    [
        "month.1", "month.2", "month.3", "month.4", "month.5", "month.6", "month.7", "month.8",
        "month.9", "month.10", "month.11", "month.12",
    ]
    .map(t)
}

const DAYS_ABBR: [&str; 7] = [
    "day.abbr.0",
    "day.abbr.1",
    "day.abbr.2",
    "day.abbr.3",
    "day.abbr.4",
    "day.abbr.5",
    "day.abbr.6",
];
const MONTHS_ABBR: [&str; 12] = [
    "month.abbr.1",
    "month.abbr.2",
    "month.abbr.3",
    "month.abbr.4",
    "month.abbr.5",
    "month.abbr.6",
    "month.abbr.7",
    "month.abbr.8",
    "month.abbr.9",
    "month.abbr.10",
    "month.abbr.11",
    "month.abbr.12",
];

/// Format a date with a strftime pattern, with day and month names (`%A`,
/// `%a`, `%B`, `%b`, `%h`) in the current language.
pub fn format_date(pattern: &str, date: Date) -> Result<String, jiff::Error> {
    let day = date.weekday().to_sunday_zero_offset() as usize;
    let month = date.month() as usize - 1;
    // Swap the name codes for the names, then let jiff do the rest.
    let mut localized = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            localized.push(c);
            continue;
        }
        let name = match chars.next() {
            Some('A') => weekday_names()[day],
            Some('a') => t(DAYS_ABBR[day]),
            Some('B') => month_names()[month],
            Some('b' | 'h') => t(MONTHS_ABBR[month]),
            Some(other) => {
                localized.push('%');
                localized.push(other);
                continue;
            }
            None => {
                localized.push('%');
                continue;
            }
        };
        localized.push_str(&name.replace('%', "%%"));
    }
    jiff::fmt::strtime::format(&localized, date)
}
