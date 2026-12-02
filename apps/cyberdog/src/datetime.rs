//! How dates and times show: the panes' Modified column, the preview, Properties and the transfers.
//!
//! The format is a chrono `strftime` pattern for a date with a time (`%d.%m.%Y %H:%M`), set in Preferences ›
//! General › Date and time. Empty, the default, follows the system's own short formats: on Windows the Region
//! settings (`HKCU\Control Panel\International`: `sShortDate`, `sShortTime` and, with seconds, `sTimeFormat`), on
//! Linux and macOS the locale's `d_fmt` and `t_fmt` (`locale d_fmt t_fmt`); ISO 8601 when neither says.
//!
//! Three forms come out of one pattern: [`short`] (the date and the time to the minute), [`long`] (with seconds, for
//! Properties) and [`time`] (the time alone, for today's transfers).

use chrono::{DateTime, Local};
use std::sync::{OnceLock, RwLock};

/// ISO 8601: what shows when the system names no format.
pub const ISO: &str = "%Y-%m-%d %H:%M";

/// The patterns Preferences offers, with what they are called; a pattern that is none of them is a custom one.
pub const PRESETS: &[(&str, &str)] = &[
    (ISO, "ISO 8601"),
    ("%d.%m.%Y %H:%M", "Day.Month.Year"),
    ("%d/%m/%Y %H:%M", "Day/Month/Year"),
    ("%m/%d/%Y %-I:%M %p", "Month/Day/Year, 12-hour"),
    ("%-d %b %Y %H:%M", "Day, month name, year"),
];

/// The three forms in use.
#[derive(Clone, Debug, PartialEq)]
struct Formats {
    short: String,
    long: String,
    time: String,
}

static IN_USE: RwLock<Option<Formats>> = RwLock::new(None);

/// Puts `pattern` in force: empty for the system's formats; a pattern that does not parse falls back to them too.
pub fn set(pattern: &str) {
    let formats = if pattern.trim().is_empty() || !valid(pattern) { system().clone() } else { of_pattern(pattern) };
    *IN_USE.write().unwrap_or_else(|e| e.into_inner()) = Some(formats);
}

fn with<R>(pick: impl FnOnce(&Formats) -> R) -> R {
    let guard = IN_USE.read().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(f) => pick(f),
        None => pick(system()),
    }
}

/// The date and the time to the minute.
pub fn short(t: &DateTime<Local>) -> String {
    with(|f| t.format(&f.short).to_string())
}

/// The date and the time to the second.
pub fn long(t: &DateTime<Local>) -> String {
    with(|f| t.format(&f.long).to_string())
}

/// The time alone, to the minute.
pub fn time(t: &DateTime<Local>) -> String {
    with(|f| t.format(&f.time).to_string())
}

/// `pattern` applied to the time now, for Preferences to show what a choice looks like; `None` when it does not
/// parse.
pub fn sample(pattern: &str) -> Option<String> {
    valid(pattern).then(|| Local::now().format(pattern).to_string())
}

/// What the system's own formats look like now.
pub fn system_sample() -> String {
    Local::now().format(&system().short).to_string()
}

/// Whether chrono reads `pattern` without an error, so formatting with it cannot fail.
pub fn valid(pattern: &str) -> bool {
    !pattern.trim().is_empty() && chrono::format::StrftimeItems::new(pattern).all(|item| !matches!(item, chrono::format::Item::Error))
}

/// The three forms of a pattern: as it is, with seconds after the minutes, and from its first hour on.
fn of_pattern(pattern: &str) -> Formats {
    let long = if pattern.contains("%S") || pattern.contains("%T") || pattern.contains("%r") {
        pattern.to_string()
    } else {
        pattern.replacen("%M", "%M:%S", 1)
    };
    let hour = ["%-H", "%-I", "%H", "%I", "%k", "%l", "%R", "%T", "%r", "%X"].iter().filter_map(|h| pattern.find(h)).min();
    let time = hour.map_or_else(|| "%H:%M".to_string(), |at| pattern[at..].to_string());
    Formats { short: pattern.to_string(), long, time }
}

/// The system's formats, read once.
fn system() -> &'static Formats {
    static SYSTEM: OnceLock<Formats> = OnceLock::new();
    SYSTEM.get_or_init(|| read_system().unwrap_or_else(|| of_pattern(ISO)))
}

#[cfg(windows)]
fn read_system() -> Option<Formats> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Control Panel\International"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let value = |name: &str| {
        text.lines().find_map(|line| {
            let mut cols = line.split_whitespace();
            (cols.next()? == name && cols.next()? == "REG_SZ").then(|| line.split("REG_SZ").nth(1).unwrap_or("").trim().to_string())
        })
    };
    let date = windows_to_strftime(&value("sShortDate")?);
    let short_time = windows_to_strftime(&value("sShortTime").unwrap_or_else(|| "HH:mm".into()));
    let long_time = windows_to_strftime(&value("sTimeFormat").unwrap_or_else(|| "HH:mm:ss".into()));
    let formats = Formats { short: format!("{date} {short_time}"), long: format!("{date} {long_time}"), time: short_time };
    (valid(&formats.short) && valid(&formats.long)).then_some(formats)
}

#[cfg(not(windows))]
fn read_system() -> Option<Formats> {
    let out = std::process::Command::new("locale").args(["d_fmt", "t_fmt"]).stdin(std::process::Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().map(|l| l.trim().trim_matches('"').to_string());
    let (date, time) = (lines.next()?, lines.next()?);
    posix_formats(&date, &time)
}

/// The locale's `d_fmt` and `t_fmt` as the three forms; `None` for the C locale's (`%m/%d/%y`, `%H:%M:%S`), which
/// is no one's choice, so ISO 8601 shows instead.
#[cfg_attr(windows, allow(dead_code))]
fn posix_formats(date: &str, time: &str) -> Option<Formats> {
    if date.is_empty() || time.is_empty() || (date == "%m/%d/%y" && time == "%H:%M:%S") {
        return None;
    }
    let long_time = time.replace("%T", "%H:%M:%S").replace("%r", "%I:%M:%S %p");
    let short_time = long_time.replace(":%S", "").replace("%S", "");
    let formats = Formats { short: format!("{date} {short_time}"), long: format!("{date} {long_time}"), time: short_time };
    (valid(&formats.short) && valid(&formats.long)).then_some(formats)
}

/// A Windows date or time picture (`dd.MM.yyyy`, `h:mm tt`) as a `strftime` pattern (`%d.%m.%Y`, `%-I:%M %p`):
/// `d dd ddd dddd`, `M MM MMM MMMM`, `y yy yyyy`, `h hh H HH`, `m mm`, `s ss`, `t tt`, text between quotes as it is.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_to_strftime(picture: &str) -> String {
    let chars: Vec<char> = picture.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // Quoted text, up to the closing quote.
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                push_literal(&mut out, chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        let token = match (c, run) {
            ('d', 1) => Some("%-d"),
            ('d', 2) => Some("%d"),
            ('d', 3) => Some("%a"),
            ('d', _) => Some("%A"),
            ('M', 1) => Some("%-m"),
            ('M', 2) => Some("%m"),
            ('M', 3) => Some("%b"),
            ('M', _) => Some("%B"),
            ('y', 1 | 2) => Some("%y"),
            ('y', _) => Some("%Y"),
            ('h', 1) => Some("%-I"),
            ('h', _) => Some("%I"),
            ('H', 1) => Some("%-H"),
            ('H', _) => Some("%H"),
            ('m', 1) => Some("%-M"),
            ('m', _) => Some("%M"),
            ('s', 1) => Some("%-S"),
            ('s', _) => Some("%S"),
            ('t', _) => Some("%p"),
            ('g', _) => Some(""),
            _ => None,
        };
        match token {
            Some(t) => {
                out.push_str(t);
                i += run;
            }
            None => {
                push_literal(&mut out, c);
                i += 1;
            }
        }
    }
    out.trim().to_string()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn push_literal(out: &mut String, c: char) {
    if c == '%' {
        out.push_str("%%");
    } else {
        out.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn when() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 3, 7, 14, 5, 9).unwrap()
    }

    #[test]
    fn reads_windows_pictures() {
        assert_eq!(windows_to_strftime("dd.MM.yyyy"), "%d.%m.%Y");
        assert_eq!(windows_to_strftime("M/d/yyyy"), "%-m/%-d/%Y");
        assert_eq!(windows_to_strftime("h:mm tt"), "%-I:%M %p");
        assert_eq!(windows_to_strftime("HH:mm:ss"), "%H:%M:%S");
        assert_eq!(windows_to_strftime("d. M. yyyy"), "%-d. %-m. %Y");
        assert_eq!(windows_to_strftime("yyyy'年'M'月'd'日'"), "%Y年%-m月%-d日");
        assert_eq!(windows_to_strftime("dddd, d MMMM yyyy"), "%A, %-d %B %Y");
    }

    #[test]
    fn reads_posix_formats_and_skips_the_c_locale() {
        let f = posix_formats("%d.%m.%Y", "%T").unwrap();
        assert_eq!((f.short.as_str(), f.long.as_str(), f.time.as_str()), ("%d.%m.%Y %H:%M", "%d.%m.%Y %H:%M:%S", "%H:%M"));
        let us = posix_formats("%m/%d/%Y", "%r").unwrap();
        assert_eq!(us.short, "%m/%d/%Y %I:%M %p");
        assert!(posix_formats("%m/%d/%y", "%H:%M:%S").is_none());
    }

    #[test]
    fn a_pattern_gives_its_three_forms() {
        let f = of_pattern("%m/%d/%Y %-I:%M %p");
        assert_eq!(when().format(&f.short).to_string(), "03/07/2026 2:05 PM");
        assert_eq!(when().format(&f.long).to_string(), "03/07/2026 2:05:09 PM");
        assert_eq!(when().format(&f.time).to_string(), "2:05 PM");
        let iso = of_pattern(ISO);
        assert_eq!(when().format(&iso.long).to_string(), "2026-03-07 14:05:09");
        assert_eq!(when().format(&iso.time).to_string(), "14:05");
    }

    #[test]
    fn checks_patterns() {
        assert!(PRESETS.iter().all(|(p, _)| valid(p)));
        assert!(!valid("%Q bad"));
        assert!(!valid("   "));
        assert_eq!(sample("%Y"), Some(Local::now().format("%Y").to_string()));
        assert_eq!(sample("%Q"), None);
    }
}
