//! Times and dates in the user's local zone.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike};

fn local(ts: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(ts, 0).single()
}

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "Good morning" and so on, by the local hour.
pub fn greeting() -> &'static str {
    match Local::now().hour() {
        4..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// "1 chat", "3 chats".
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Today as "Tuesday, 15 Dec 2026".
pub fn today() -> String {
    let d = Local::now().date_naive();
    format!("{}, {} {} {}", weekday(d), d.day(), MONTHS[d.month0() as usize], d.year())
}

/// "14:05" for a message bubble.
pub fn clock(ts: i64) -> String {
    local(ts).map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

/// The chat list's stamp: the time today, "Yesterday", a weekday this week, else a date.
pub fn stamp(ts: i64) -> String {
    if ts <= 0 {
        return String::new(); // a chat with no message yet
    }
    let Some(t) = local(ts) else { return String::new() };
    let today = Local::now().date_naive();
    let days = (today - t.date_naive()).num_days();
    match days {
        0 => clock(ts),
        1 => "Yesterday".into(),
        2..=6 => DAYS[t.weekday().num_days_from_monday() as usize].into(),
        _ => t.format("%d/%m/%y").to_string(),
    }
}

/// A scheduled time: "Today 17:30", "Tomorrow 08:00", "Monday 09:00", "3 Jan 2027, 08:00".
pub fn when(ts: i64) -> String {
    let Some(t) = local(ts) else { return String::new() };
    let d = t.date_naive();
    let today = Local::now().date_naive();
    match (d - today).num_days() {
        -1 => format!("Yesterday {}", clock(ts)),
        0 => format!("Today {}", clock(ts)),
        1 => format!("Tomorrow {}", clock(ts)),
        2..=6 => format!("{} {}", DAYS[d.weekday().num_days_from_monday() as usize], clock(ts)),
        _ if d.year() == today.year() => format!("{} {}, {}", d.day(), MONTHS[d.month0() as usize], clock(ts)),
        _ => format!("{} {} {}, {}", d.day(), MONTHS[d.month0() as usize], d.year(), clock(ts)),
    }
}

/// "Monday" for a date.
pub fn weekday(d: NaiveDate) -> &'static str {
    DAYS[d.weekday().num_days_from_monday() as usize]
}

pub fn day(ts: i64) -> Option<NaiveDate> {
    local(ts).map(|t| t.date_naive())
}

/// A day separator in a chat: "Today", "Yesterday", "Monday", or "3 Dec 2026".
pub fn day_label(d: NaiveDate) -> String {
    let today = Local::now().date_naive();
    match (today - d).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => DAYS[d.weekday().num_days_from_monday() as usize].into(),
        _ => format!("{} {} {}", d.day(), MONTHS[d.month0() as usize], d.year()),
    }
}
