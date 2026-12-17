//! Scheduled messages. The bridge keeps and sends them; this module reads the time the user
//! types, shows what's waiting and runs the actions on it.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use rune::{Color, El, Tx, col, el, row, text, text_input};

use crate::bridge::{Command, Scheduled};
use crate::composer::{Composer, Forward};
use crate::theme::{Pal, ty};
use crate::{State, format, fmt};

/// When "tomorrow" or a weekday comes without a time.
const DEFAULT_HOUR: u32 = 8;

const WEEKDAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
/// The same days in Indonesian, which the field reads too.
const HARI: [&[&str]; 7] = [&["senin", "sen"], &["selasa", "sel"], &["rabu", "rab"], &["kamis", "kam"], &["jumat", "jum'at", "jum"], &["sabtu", "sab"], &["minggu", "ahad", "min"]];

/// The weekday a word names, from Monday as 0, in English ("wed", "wednesday") or Indonesian ("rabu").
fn weekday_of(w: &str) -> Option<usize> {
    WEEKDAYS.iter().position(|d| *d == w || (w.len() >= 3 && d.starts_with(w))).or_else(|| HARI.iter().position(|names| names.contains(&w)))
}

/// Reads a send time: "17:30", "17.30", "tomorrow 8", "monday 09:00", "16/12 14:00", "30m", "2h".
/// Indonesian reads the same way: "besok 8", "senin jam 9", "lusa", "30 menit", "2 jam".
/// A bare time already past today means tomorrow. `None` unless it's after `now`.
pub fn parse_when(input: &str, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let s = input.trim().to_lowercase();
    if let Some(d) = relative(&s) {
        return Some(now + d);
    }
    let today = now.date_naive();
    let (mut date, mut time, mut weekday) = (None, None, false);
    for w in s.split_whitespace() {
        if let Some(i) = weekday_of(w) {
            let ahead = (i as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
            date = Some(today + Duration::days(ahead));
            weekday = true;
            continue;
        }
        match w {
            // "today" pins today: a time already past is refused, not moved to tomorrow.
            "today" | "ini" => date = Some(today),
            "at" | "on" | "jam" | "pukul" | "pk" | "hari" => {}
            "tomorrow" | "tmr" | "tmrw" | "besok" | "bsk" => date = Some(today + Duration::days(1)),
            "lusa" => date = Some(today + Duration::days(2)),
            _ => match (clock_time(w), day_month(w, today)) {
                (Some(t), _) => time = Some(t),
                (_, Some(d)) => date = Some(d),
                _ => return None,
            },
        }
    }
    let at = |d: NaiveDate, t: NaiveTime| Local.from_local_datetime(&d.and_time(t)).earliest();
    let at = match (date, time) {
        (None, None) => return None,
        (None, Some(t)) => at(today, t).filter(|a| *a > now).or_else(|| at(today + Duration::days(1), t))?,
        (Some(d), t) => {
            let t = t.unwrap_or(NaiveTime::from_hms_opt(DEFAULT_HOUR, 0, 0)?);
            let first = at(d, t)?;
            if weekday && first <= now { at(d + Duration::days(7), t)? } else { first }
        }
    };
    (at > now).then_some(at)
}

/// Days the picker offers, from today.
const PICK_DAYS: i64 = 7;
/// Hours the picker offers.
const PICK_HOURS: [u32; 6] = [8, 10, 13, 16, 19, 21];

/// How the picker writes the day `off` days from today, in words `parse_when` reads back.
fn day_word(off: i64, today: NaiveDate) -> String {
    match off {
        0 => "today".into(),
        1 => "tomorrow".into(),
        _ => WEEKDAYS[(today + Duration::days(off)).weekday().num_days_from_monday() as usize].into(),
    }
}

/// The day and time the picker puts in the field. A day without a time takes the time already
/// picked, else the next whole hour today or 08.00 on a later day.
fn pick(day: Option<i64>, hour: Option<(u32, u32)>, now: DateTime<Local>) -> String {
    let next_hour = (now.hour() + 1).min(23);
    let day = day.unwrap_or_else(|| if hour.is_some_and(|(h, m)| (h, m) > (now.hour(), now.minute())) { 0 } else { 1 });
    let (h, m) = hour.unwrap_or(if day == 0 { (next_hour, 0) } else { (DEFAULT_HOUR, 0) });
    format!("{} {h:02}:{m:02}", day_word(day, now.date_naive()))
}

/// "30m", "+30 min", "2h", "2 hours", "1d", "1 day".
fn relative(s: &str) -> Option<Duration> {
    let s = s.trim_start_matches('+').trim();
    let digits = s.find(|c: char| !c.is_ascii_digit())?;
    let n: i64 = s[..digits].parse().ok().filter(|n| *n > 0)?;
    match s[digits..].trim() {
        "m" | "min" | "mins" | "minute" | "minutes" | "menit" | "mnt" => Some(Duration::minutes(n)),
        "h" | "hr" | "hrs" | "hour" | "hours" | "jam" => Some(Duration::hours(n)),
        "d" | "day" | "days" | "hari" => Some(Duration::days(n)),
        _ => None,
    }
}

/// "17:30", "17.30" or "17".
fn clock_time(w: &str) -> Option<NaiveTime> {
    let (h, m) = match w.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, m),
        Some(_) => return None,
        None => (w, "0"),
    };
    if h.is_empty() || h.len() > 2 {
        return None;
    }
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

/// "16/12", "16-12" or "16/12/2026". Without a year, a date already past is next year's.
fn day_month(w: &str, today: NaiveDate) -> Option<NaiveDate> {
    let mut parts = w.split(['/', '-']);
    let d: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    match parts.next() {
        Some(y) => {
            let y: i32 = y.parse().ok()?;
            NaiveDate::from_ymd_opt(if y < 100 { 2000 + y } else { y }, m, d)
        }
        None => {
            let this = NaiveDate::from_ymd_opt(today.year(), m, d)?;
            if this < today { NaiveDate::from_ymd_opt(today.year() + 1, m, d) } else { Some(this) }
        }
    }
}

impl Scheduled {
    /// Needs the user: it didn't go on its own.
    pub fn needs_check(&self) -> bool {
        matches!(self.state.as_str(), "missed" | "failed" | "unknown")
    }

    fn state_label(&self) -> Option<&'static str> {
        match self.state.as_str() {
            "sending" => Some("Sending…"),
            "missed" => Some("Missed"),
            "failed" => Some("Failed"),
            "unknown" => Some("May have been sent"),
            _ => None,
        }
    }

    /// One line of what it sends.
    fn preview(&self) -> String {
        let text = self.text.replace('\n', " ");
        match (&self.forward, text.is_empty()) {
            (Some(m), true) => format!("↪ {}", m.line()),
            (Some(m), false) => format!("↪ {} · {text}", m.line()),
            (None, false) => text,
            (None, true) => self.files.first().and_then(|f| std::path::Path::new(f).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }
}

/// A scheduled message open in the composer for editing, and the composer it replaced.
pub struct SchedEdit {
    pub id: String,
    before: Composer,
}

impl State {
    /// Opens the time picker above the composer, with the caret in its time field.
    pub fn ask_schedule(&mut self, tx: &mut Tx) {
        if self.open.is_none() {
            return;
        }
        if self.editing.is_some() {
            self.notify("Finish editing first", tx);
            return;
        }
        if !std::mem::replace(&mut self.scheduling, true) {
            self.when.clear();
        }
        self.mode = crate::Mode::Insert;
        self.pane = crate::Pane::Chat;
        tx.focus("when", false);
    }

    /// The clock button: opens the picker, or closes it.
    pub fn toggle_schedule(&mut self, tx: &mut Tx) {
        if !self.close_schedule() {
            self.ask_schedule(tx);
        } else {
            self.insert_composer(tx);
        }
    }

    /// Closes the picker. An edit is dropped and the composer it replaced comes back. Whether
    /// the picker was open.
    pub fn close_schedule(&mut self) -> bool {
        if let Some(e) = self.sched_edit.take() {
            self.restore_composer(e.before);
        }
        std::mem::take(&mut self.scheduling)
    }

    /// Schedules the draft at the time picked, or saves the edit; Enter and the send button do
    /// this while the picker is open.
    pub fn schedule_draft(&mut self, tx: &mut Tx) {
        let text = self.draft.text.trim().to_owned();
        let Some(open) = &self.open else { return };
        let at = parse_when(&self.when.text, Local::now());
        let problem = if text.is_empty() && self.attachments.is_empty() && self.forward.is_none() {
            Some("Write a message first")
        } else if at.is_none() {
            Some("Pick a time first")
        } else if self.editing.is_some() {
            Some("Finish editing first")
        } else if self.forward.as_ref().is_some_and(|f| !f.more.is_empty()) {
            Some("Schedule one forwarded message at a time")
        } else {
            None
        };
        let (None, Some(at)) = (problem, at) else {
            self.notify(problem.unwrap_or_default(), tx);
            return;
        };
        let jid = open.jid.clone();
        let reply = self.reply.take().unwrap_or_default();
        let forward = self.forward.take();
        let mut text = text;
        let mentions = self.take_tags(&mut text);
        let files = std::mem::take(&mut self.attachments).into_iter().map(|f| f.to_string_lossy().into_owned()).collect();
        let at = at.timestamp();
        self.draft.clear();
        self.when.clear();
        self.scheduling = false;
        match self.sched_edit.take() {
            Some(e) => {
                self.send(Command::ScheduleUpdate { id: e.id, jid, text, reply, mentions, files, at });
                self.restore_composer(e.before);
                self.notify(format!("Schedule changed · {}", fmt::when(at)), tx);
            }
            None => {
                self.send(match forward {
                    Some(f) => Command::ScheduleForward { jid, from: f.from, id: f.id, text, at },
                    None => Command::Schedule { jid, text, reply, mentions, files, at },
                });
                self.notify(format!("Scheduled {}", fmt::when(at)), tx);
            }
        }
        self.insert_composer(tx);
    }

    /// Switches the sidebar between the chats and every scheduled message.
    pub fn toggle_sched_view(&mut self) {
        self.sched_view = !self.sched_view;
        self.archived_view = false;
        self.themes.open = false;
        self.close_shelf();
        self.sched_cursor = 0;
        self.pane = crate::Pane::List;
    }

    /// Opens the chat of the scheduled message under the sidebar cursor.
    pub fn open_sched_chat(&mut self, tx: &mut Tx) {
        let Some(m) = self.scheduled.get(self.sched_cursor) else { return };
        let jid = m.jid.clone();
        let name = self.chats.iter().find(|c| c.jid == jid).map(|c| c.name.clone()).unwrap_or_default();
        self.open_chat(jid, name, false, tx);
    }

    pub fn sched_send_now(&mut self, id: &str, tx: &mut Tx) {
        if !matches!(self.conn, crate::Conn::Ready) {
            self.notify("Sends once online", tx);
        }
        self.send(Command::ScheduleSend { id: id.to_owned() });
    }

    pub fn sched_cancel(&mut self, id: &str, tx: &mut Tx) {
        if self.sched_edit.as_ref().is_some_and(|e| e.id == id) {
            self.close_schedule();
        }
        self.send(Command::ScheduleCancel { id: id.to_owned(), on: false });
        self.notify("Schedule deleted", tx);
    }

    /// Opens a scheduled message in its chat's composer, with its files, reply, tags and time,
    /// to change and save. The composer it replaces comes back after.
    pub fn sched_edit(&mut self, id: &str, tx: &mut Tx) {
        let Some(m) = self.scheduled.iter().find(|m| m.id == id).cloned() else { return };
        if m.state == "sending" {
            return;
        }
        self.ask = None;
        let name = self.chats.iter().find(|c| c.jid == m.jid).map(|c| c.name.clone()).unwrap_or_default();
        self.open_chat(m.jid.clone(), name, false, tx);
        self.load_edit(m);
        self.insert_composer(tx);
    }

    /// Puts scheduled message `m` in the composer, keeping what was there to restore.
    fn load_edit(&mut self, m: Scheduled) {
        self.close_schedule();
        self.sched_edit = Some(SchedEdit { id: m.id.clone(), before: self.take_composer() });
        self.restore_composer(Composer {
            text: m.text,
            files: m.files.iter().map(Into::into).collect(),
            reply: Some(m.reply).filter(|r| !r.is_empty()),
            // What it forwards is the bridge's: shown here, not changed.
            forward: m.forward.map(|f| Forward { from: String::new(), id: String::new(), line: f.line(), more: Vec::new() }),
            tagged: m.mentions,
        });
        self.scheduling = true;
        let now = Local::now();
        let when = Local.timestamp_opt(m.at, 0).single().filter(|t| *t > now).map(|t| match (t.date_naive() - now.date_naive()).num_days() {
            off @ 0..PICK_DAYS => format!("{} {}", day_word(off, now.date_naive()), t.format("%H:%M")),
            _ => t.format("%d/%m/%Y %H:%M").to_string(),
        }).unwrap_or_default();
        let end = when.len();
        self.when.replace_text(when);
        self.when.set_caret(end);
    }

    /// The edit scene: message `id` open for editing.
    pub fn scene_edit(&mut self, id: &str) {
        if let Some(m) = self.scheduled.iter().find(|m| m.id == id).cloned() {
            self.load_edit(m);
        }
    }

    /// Unschedules the message being edited: it stays in the composer as a plain draft, after
    /// what was there before.
    pub fn sched_to_draft(&mut self, tx: &mut Tx) {
        let Some(e) = self.sched_edit.take() else { return };
        self.send(Command::ScheduleCancel { id: e.id, on: true });
        self.keep_edit(e.before);
        self.insert_composer(tx);
        self.notify("Moved to draft", tx);
    }

    /// Leaves the edit in the composer as a plain draft, after what was there `before`.
    fn keep_edit(&mut self, before: Composer) {
        self.scheduling = false;
        let cur = self.take_composer();
        let text = match (before.text.trim(), cur.text.trim()) {
            ("", cur) => cur.to_owned(),
            (old, "") => old.to_owned(),
            (old, cur) => format!("{old}\n{cur}"),
        };
        self.restore_composer(Composer {
            text,
            files: before.files.into_iter().chain(cur.files).collect(),
            reply: cur.reply.or(before.reply),
            forward: before.forward,
            tagged: before.tagged.into_iter().chain(cur.tagged).collect(),
        });
    }

    /// Takes the bridge's list, and says when one needs a look or went out.
    pub fn set_scheduled(&mut self, items: Vec<Scheduled>, tx: &mut Tx) {
        let checks = |v: &[Scheduled]| v.iter().filter(|m| m.needs_check()).count();
        let more = checks(&items) > checks(&self.scheduled);
        let sent = self.scheduled.iter().any(|o| o.state == "sending" && !items.iter().any(|n| n.id == o.id));
        self.scheduled = items;
        self.sched_cursor = self.sched_cursor.min(self.scheduled.len().saturating_sub(1));
        // The message in the composer was sent, or an agent cancelled it: keep what the user wrote.
        if let Some(e) = self.sched_edit.take_if(|e| !self.scheduled.iter().any(|m| m.id == e.id)) {
            self.keep_edit(e.before);
            self.attachments.retain(|f| f.exists());
            self.notify(if sent { "Already sent. Edit kept as draft" } else { "Schedule cancelled. Kept as draft" }, tx);
            return;
        }
        if more {
            self.notify(self.style.tip("A scheduled message was missed", "Space T"), tx);
        } else if sent {
            self.notify("Scheduled message sent", tx);
        }
    }

    fn chat_name(&self, jid: &str) -> String {
        let name = self.chats.iter().find(|c| c.jid == jid).map_or(jid, |c| c.name.as_str());
        format::name(name, self.sensor)
    }
}

/// One scheduled message of the open chat: when, what, and what can be done with it.
fn item(s: &State, m: &Scheduled, p: &Pal) -> El {
    let id = m.id.clone();
    let alert = m.needs_check();
    let tint = if alert { p.danger } else { p.accent };
    let mut head = row().gap(8.0).center_y().child(icons_clock(tint)).child(text(fmt::when(m.at)).font(ty::SMALL).color(tint));
    if let Some(l) = m.state_label() {
        head = head.child(text(l).font(ty::SMALL).color(if alert { p.danger } else { p.muted }).truncate().shrink());
    }
    let mut body = row().gap(6.0).center_y();
    if !m.files.is_empty() {
        body = body.child(crate::icons::clip(p.muted).size(14.0, 14.0));
        if m.files.len() > 1 {
            body = body.child(text(m.files.len().to_string()).font(ty::SMALL).color(p.muted));
        }
    }
    let preview = text(m.preview()).font(ty::PREVIEW).color(p.muted).truncate().shrink();
    body = body.child(if s.sensor { preview.blur(5.0) } else { preview });
    let mut r = row().key(format!("sched/{id}")).w_full().px(10.0).py(6.0).gap(10.0).center_y().radius(8.0)
        .fill(p.field)
        .child(col().grow(1.0).shrink().gap(2.0).child(head).child(body));
    if let Some(a) = s.asking_sched(&m.id, true) {
        return r.border(1.5, p.danger.alpha(0.6)).child(crate::ask::buttons(a, !s.style.is_simple(), p));
    }
    if m.state != "sending" {
        let (a, b, c) = (id.clone(), id.clone(), id);
        r = r
            .child(small("Edit", format!("sched-edit/{a}"), p).on_press(move |s: &mut State, tx: &mut Tx| s.sched_edit(&a, tx)))
            .child(small("Send now", format!("sched-send/{b}"), p).on_press(move |s: &mut State, tx: &mut Tx| s.sched_send_now(&b, tx)))
            .child(
                el().key(format!("sched-x/{c}")).role("button").label("Delete schedule").size(26.0, 26.0).radius(13.0).center().hover_fill(p.hover)
                    .child(text("✕").font(ty::SMALL).color(p.muted))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        let jid = s.open.as_ref().map(|o| o.jid.clone()).unwrap_or_default();
                        s.ask(crate::ask::Ask { what: crate::ask::What::DeleteSched, jid, id: c.clone(), name: String::new(), in_chat: true, more: Vec::new() }, tx);
                    }),
            );
    }
    r
}

fn icons_clock(c: Color) -> El {
    crate::icons::clock(c).size(14.0, 14.0)
}

fn small(label: &str, key: String, p: &Pal) -> El {
    row().key(key).role("button").label(label.to_owned()).h(26.0).px(10.0).center_y().radius(13.0).hover_fill(p.hover)
        .border(1.0, p.line)
        .child(text(label.to_owned()).font(ty::SMALL).color(p.text))
}

/// A day the picker offers: its name over its date.
fn day_tile(name: &str, date: u32, key: String, on: bool, p: &Pal) -> El {
    let (fg, sub) = if on { (p.on_accent, p.on_accent.alpha(0.75)) } else { (p.text, p.muted) };
    let tile = col().key(key).role("button").label(name.to_owned()).w(72.0).h(56.0).radius(12.0).center().gap(2.0)
        .fill(if on { p.accent } else { Color::TRANSPARENT })
        .press_scale(0.96)
        .child(text(name.to_owned()).font(ty::META).color(sub))
        .child(text(date.to_string()).font(ty::H2).color(fg));
    if on { tile } else { tile.hover_fill(p.hover) }
}

/// An hour the picker offers; `open` is false for one already past.
fn hour_chip(label: &str, key: String, on: bool, open: bool, p: &Pal) -> El {
    let fg = if on { p.on_accent } else if open { p.text } else { p.faint };
    let r = row().key(key).role("button").label(label.to_owned()).h(34.0).px(14.0).center_y().radius(10.0)
        .fill(if on { p.accent } else { p.hover })
        .child(text(label.to_owned()).font(ty::SMALL).color(fg));
    match (on, open) {
        (true, _) => r,
        (false, true) => r.hover_fill(p.selected).press_scale(0.96),
        (false, false) => r.disabled(true),
    }
}

/// The open chat's scheduled messages, above the composer.
pub fn strip(s: &State, p: &Pal) -> El {
    let Some(open) = &s.open else { return el() };
    let editing = s.sched_edit.as_ref().map(|e| e.id.as_str());
    let items: Vec<&Scheduled> = s.scheduled.iter().filter(|m| m.jid == open.jid && Some(m.id.as_str()) != editing).collect();
    if items.is_empty() {
        return el();
    }
    let mut list = col().key("sched-strip").w_full().px(16.0).pt(10.0).gap(6.0).fill(p.header);
    for m in items.iter().take(3) {
        list = list.child(item(s, m, p));
    }
    if items.len() > 3 {
        list = list.child(text(format!("{} more", items.len() - 3)).font(ty::META).color(p.faint));
    }
    list
}

/// The time picker above the composer, open while scheduling the draft.
pub fn bar(s: &State, p: &Pal) -> El {
    if !s.scheduling || s.open.is_none() {
        return el();
    }
    let now = Local::now();
    let today = now.date_naive();
    let at = parse_when(&s.when.text, now);
    let on_day = at.map(|a| (a.date_naive() - today).num_days());
    let on_hour = at.map(|a| (a.hour(), a.minute()));
    let set = |s: &mut State, v: String| {
        let end = v.len();
        s.when.replace_text(v);
        s.when.set_caret(end);
    };

    let (summary, color) = match (&at, s.when.text.trim().is_empty()) {
        (Some(at), _) => (fmt::when(at.timestamp()), p.text),
        (None, true) => ("Pick a time".to_owned(), p.muted),
        (None, false) => ("Invalid time".to_owned(), p.danger),
    };
    let field = text_input(&s.when, ty::PREVIEW)
        .key("when")
        .label("Send time")
        .placeholder("monday 9, besok 8, 30m", p.faint)
        .color(p.text)
        .caret_color(p.accent)
        .w(240.0)
        .h(36.0)
        .px(14.0)
        .align_y(rune::Align::Center)
        .radius(10.0)
        .fill(p.header)
        .focus_border(p.accent)
        .on_edit(|s: &mut State| &mut s.when)
        .on_submit(|s: &mut State, tx: &mut Tx| s.schedule_draft(tx))
        .on_focus_change(|s: &mut State, on, _: &mut Tx| s.field_focus(crate::Pane::Chat, on));
    let head = row().w_full().gap(12.0).center_y()
        .child(
            el().size(36.0, 36.0).radius(18.0).center().fill(p.selected)
                .child(crate::icons::clock(p.accent)),
        )
        .child(
            text(summary).font(ty::H2).color(color).truncate().grow(1.0).shrink(),
        )
        .child(field)
        .child(if s.sched_edit.is_some() && s.forward.is_none() {
            small("Move to draft", "sched-to-draft".into(), p).h(32.0).radius(16.0).on_press(|s: &mut State, tx: &mut Tx| s.sched_to_draft(tx))
        } else {
            el()
        })
        .child(
            el().key("schedule-close").role("button").label("Cancel scheduling").help("Esc").size(32.0, 32.0).radius(16.0).center().hover_fill(p.hover)
                .child(text("✕").font(ty::SMALL).color(p.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.toggle_schedule(tx)),
        );

    let mut days = row().gap(6.0);
    for off in 0..PICK_DAYS {
        let d = today + Duration::days(off);
        let name = match off {
            0 => "Today",
            1 => "Tomorrow",
            _ => &fmt::weekday(d)[..3],
        };
        days = days.child(day_tile(name, d.day(), format!("pick-day/{off}"), on_day == Some(off), p).on_press(move |s: &mut State, _: &mut Tx| {
            let hour = parse_when(&s.when.text, Local::now()).map(|a| (a.hour(), a.minute()));
            set(s, pick(Some(off), hour, Local::now()));
        }));
    }
    let mut hours = row().gap(6.0).wrap();
    for h in PICK_HOURS {
        // On today, hours already past can't be picked.
        let open = on_day != Some(0) || (h, 0) > (now.hour(), now.minute());
        let c = hour_chip(&format!("{h:02}:00"), format!("pick-hour/{h}"), on_hour == Some((h, 0)), open, p);
        hours = hours.child(if open {
            c.on_press(move |s: &mut State, _: &mut Tx| {
                let now = Local::now();
                let day = parse_when(&s.when.text, now).map(|a| (a.date_naive() - now.date_naive()).num_days());
                set(s, pick(day, Some((h, 0)), now));
            })
        } else {
            c
        });
    }

    el().key("schedule-bar").w_full().px(16.0).pt(12.0).fill(p.header).child(
        col().w_full().padding(16.0).gap(14.0).radius(16.0).fill(p.field)
            .shadow(6.0, 18.0, p.shadow.alpha(0.25))
            .child(head)
            .child(el().w_full().h(1.0).fill(p.line))
            .child(days)
            .child(hours),
    )
}

/// The sidebar's list of every scheduled message, soonest first, in place of the chats.
pub fn sidebar_list(s: &State, p: &Pal) -> El {
    if s.scheduled.is_empty() {
        return col().w_full().pt(24.0).center().child(text("No scheduled messages").font(ty::PREVIEW).color(p.faint));
    }
    let mut list = col().key("sched-list").role("listbox").label("Scheduled").w_full().px(8.0).pb(8.0).gap(2.0);
    let editing = s.sched_edit.as_ref().map(|e| e.id.as_str());
    for (i, m) in s.scheduled.iter().enumerate() {
        let cursor = s.pane == crate::Pane::List && i == s.sched_cursor;
        list = list.child(sidebar_row(s, m, i, cursor, editing == Some(m.id.as_str()), p));
    }
    list
}

fn sidebar_row(s: &State, m: &Scheduled, i: usize, cursor: bool, selected: bool, p: &Pal) -> El {
    let alert = m.needs_check();
    let name = s.chat_name(&m.jid);
    let when = text(fmt::when(m.at)).font(ty::META).color(if alert { p.danger } else { p.accent });
    let mut line2 = row().w_full().gap(6.0).center_y();
    if let Some(l) = m.state_label() {
        line2 = line2.child(text(l).font(ty::PREVIEW).color(if alert { p.danger } else { p.muted }));
    }
    if !m.files.is_empty() {
        line2 = line2.child(crate::icons::clip(p.muted).size(14.0, 14.0));
    }
    let preview = text(m.preview()).font(ty::PREVIEW).color(p.muted).truncate().grow(1.0).shrink();
    line2 = line2.child(if s.sensor && !cursor { preview.blur(5.0) } else { preview });
    let asking = s.asking_sched(&m.id, false);
    if let Some(a) = asking {
        line2 = row().w_full().child(crate::ask::buttons(a, !s.style.is_simple(), p));
    }
    let jid = m.jid.clone();
    let mut r = row().key(format!("sched-row/{}", m.id)).role("option").label(name.clone()).w_full().h(68.0).px(10.0).gap(12.0).center_y().radius(12.0)
        .fill(if selected { p.selected } else if cursor { p.hover } else { Color::TRANSPARENT })
        .hover_fill(if selected { p.selected } else { p.hover })
        .child(crate::ui::avatar_pic(crate::ui::chat_pic(s, &m.jid).filter(|_| s.chat_focused(&m.jid)), &m.jid, &name, 46.0, p.dark))
        .child(
            col().grow(1.0).shrink().gap(4.0)
                .child(row().w_full().gap(8.0).center_y().child(text(name).font(ty::NAME).color(p.text).truncate().grow(1.0)).child(when))
                .child(line2),
        )
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.sched_cursor = i;
            let name = s.chats.iter().find(|c| c.jid == jid).map(|c| c.name.clone()).unwrap_or_default();
            s.open_chat(jid.clone(), name, false, tx);
        });
    if asking.is_some() {
        r = r.border(1.5, p.danger.alpha(0.6));
    } else if cursor {
        r = r.border(1.5, p.accent.alpha(0.55));
    }
    r
}

/// A scheduled message on the overview: its chat, what it says, and when it goes.
pub fn overview_row(s: &State, m: &Scheduled, cursor: bool, p: &Pal) -> El {
    let alert = m.needs_check();
    let preview = m.preview();
    let label = m.state_label().map(|l| format!("{l} · ")).unwrap_or_default();
    let line2 = text(format!("{label}{preview}")).font(ty::PREVIEW).color(if alert { p.danger } else { p.muted }).truncate().grow(1.0).shrink();
    let name = s.chats.iter().find(|c| c.jid == m.jid).map_or(m.jid.as_str(), |c| c.name.as_str());
    let when = text(fmt::when(m.at)).font(ty::META).color(if alert { p.danger } else { p.accent });
    crate::overview::line(s, format!("ov-sched/{}", m.id), &m.jid, name, line2, when, cursor, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Local> {
        // Monday 15 Dec 2025, 10:00.
        Local.with_ymd_and_hms(2025, 12, 15, 10, 0, 0).unwrap()
    }

    fn hm(t: DateTime<Local>) -> (u32, u32, u32) {
        (t.day(), t.hour(), t.minute())
    }

    #[test]
    fn reads_times() {
        assert_eq!(parse_when("17:30", now()).map(hm), Some((15, 17, 30)));
        assert_eq!(parse_when("09.00", now()).map(hm), Some((16, 9, 0)), "a time past today is tomorrow");
        assert_eq!(parse_when("tomorrow", now()).map(hm), Some((16, 8, 0)));
        assert_eq!(parse_when("tomorrow 8", now()).map(hm), Some((16, 8, 0)));
        assert_eq!(parse_when("wednesday at 13:15", now()).map(hm), Some((17, 13, 15)));
        assert_eq!(parse_when("wed 9", now()).map(hm), Some((17, 9, 0)));
        assert_eq!(parse_when("monday 9", now()).map(hm), Some((22, 9, 0)), "this Monday's 9:00 has passed");
        assert_eq!(parse_when("mon 11", now()).map(hm), Some((15, 11, 0)));
        assert_eq!(parse_when("20/12 14:00", now()).map(hm), Some((20, 14, 0)));
        assert_eq!(parse_when("30m", now()).map(hm), Some((15, 10, 30)));
        assert_eq!(parse_when("2 hours", now()).map(hm), Some((15, 12, 0)));
        assert_eq!(parse_when("today 13:00", now()).map(hm), Some((15, 13, 0)));
        // Indonesian words read the same way.
        assert_eq!(parse_when("besok jam 8", now()).map(hm), Some((16, 8, 0)));
        assert_eq!(parse_when("lusa", now()).map(hm), Some((17, 8, 0)));
        assert_eq!(parse_when("rabu pukul 13.15", now()).map(hm), Some((17, 13, 15)));
        assert_eq!(parse_when("senin 9", now()).map(hm), Some((22, 9, 0)));
        assert_eq!(parse_when("hari ini 13:00", now()).map(hm), Some((15, 13, 0)));
        assert_eq!(parse_when("30 menit", now()).map(hm), Some((15, 10, 30)));
        assert_eq!(parse_when("2 jam", now()).map(hm), Some((15, 12, 0)));
    }

    #[test]
    fn picks_read_back() {
        for off in 0..PICK_DAYS {
            for h in PICK_HOURS.into_iter().filter(|h| off > 0 || *h > 10) {
                let at = parse_when(&pick(Some(off), Some((h, 0)), now()), now()).expect("a pick parses");
                assert_eq!((at.day(), at.hour()), (15 + off as u32, h));
            }
        }
        assert_eq!(pick(Some(0), None, now()), "today 11:00");
        assert_eq!(pick(None, Some((9, 0)), now()), "tomorrow 09:00", "9.00 has passed today");
    }

    #[test]
    fn refuses_nonsense_and_the_past() {
        for s in ["", "later", "25:00", "17:3", "1/1/2020 10:00", "0m", "today 09:00"] {
            assert_eq!(parse_when(s, now()), None, "{s:?}");
        }
    }
}
