//! How the user organises chats in Keely alone: muted chats, reminders, chats marked as handled
//! and saved replies. None of it is WhatsApp's: it lives in `local.json` in the data folder and
//! never reaches the phone. Only decisions here; `State` loads, saves and acts on them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{DateTime, Datelike, Duration, Local as Tz, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::bridge::{Chat, LocalReq, Member};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Local {
    /// Chats that post no notification and don't count on the app's badge.
    pub muted: BTreeSet<String>,
    /// Chats put aside, with when they come back (Unix seconds).
    pub snoozed: BTreeMap<String, i64>,
    /// Chats marked as handled, with the time of their last message then. A newer message
    /// makes the chat wait again.
    pub handled: BTreeMap<String, i64>,
    /// Saved replies, by the word typed after "/" in an empty composer.
    pub snippets: BTreeMap<String, String>,
    /// Chats where someone called for the user by name since they were last opened.
    pub mentioned: BTreeSet<String>,
    /// Words that ring even in a muted chat, in lower case.
    pub keywords: BTreeSet<String>,
    /// Messages kept to come back to, newest first.
    pub saved: Vec<Saved>,
    /// Hours of the day without notifications, as (from, to): (22, 7) is the night.
    pub quiet: Option<(u32, u32)>,
    /// Messages go out at once, with no moment to take them back.
    pub no_undo: bool,
    /// Messages held for that moment. One still here at the next start comes back as a draft.
    pub outbox: Vec<Held>,
}

/// A message kept to come back to. It holds what it said, so the list reads without its chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub jid: String,
    pub id: String,
    /// The chat's name when it was saved.
    pub chat: String,
    /// One line of the message.
    pub line: String,
    pub ts: i64,
    /// When to bring it up again (Unix seconds), if asked.
    pub remind: Option<i64>,
}

/// A text message written and sent, held for a moment so it can be taken back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub jid: String,
    pub text: String,
    pub reply: String,
    pub mentions: Vec<Member>,
    /// The link it sends with its preview, "" for none.
    pub link: String,
}

/// What the chat list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Filter {
    #[default]
    All,
    Unread,
    /// Chats that wait for the user's answer.
    Reply,
    Groups,
    /// Chats where someone called for the user by name.
    Mentions,
}

impl Filter {
    pub const ALL: [Filter; 5] = [Filter::All, Filter::Unread, Filter::Reply, Filter::Groups, Filter::Mentions];

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Unread => "Unread",
            Filter::Reply => "Reply",
            Filter::Groups => "Groups",
            Filter::Mentions => "@",
        }
    }

    /// The filter `delta` places on, going round.
    pub fn step(self, delta: isize) -> Filter {
        let i = Self::ALL.iter().position(|f| *f == self).unwrap_or(0) as isize;
        Self::ALL[(i + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

fn unread(c: &Chat) -> bool {
    c.unread > 0 || c.marked_unread
}

impl Local {
    pub fn muted(&self, jid: &str) -> bool {
        self.muted.contains(jid)
    }

    /// When chat `jid` comes back, while it's still put aside at `now`.
    pub fn snoozed_until(&self, jid: &str, now: i64) -> Option<i64> {
        self.snoozed.get(jid).copied().filter(|at| *at > now)
    }

    /// A reminder for chat `jid` has come due.
    pub fn due(&self, jid: &str, now: i64) -> bool {
        self.snoozed.get(jid).is_some_and(|at| *at <= now)
    }

    /// Whether chat `c` waits for the user: a due reminder, or someone who seems to wait for an
    /// answer, unless the chat is put aside or was marked as handled since.
    pub fn waiting(&self, c: &Chat, now: i64) -> bool {
        if self.due(&c.jid, now) {
            return true;
        }
        c.needs_reply && self.snoozed_until(&c.jid, now).is_none() && self.handled.get(&c.jid).is_none_or(|at| c.last_ts > *at)
    }

    pub fn shows(&self, filter: Filter, c: &Chat, now: i64) -> bool {
        match filter {
            Filter::All => true,
            Filter::Unread => unread(c),
            Filter::Reply => self.waiting(c, now),
            Filter::Groups => c.jid.ends_with("@g.us"),
            Filter::Mentions => self.mentioned.contains(&c.jid),
        }
    }

    /// How many chats each filter shows, archived ones aside.
    pub fn count(&self, filter: Filter, chats: &[Chat], now: i64) -> usize {
        chats.iter().filter(|c| !c.archived && self.shows(filter, c, now)).count()
    }

    /// The number on the app's icon: unread chats that aren't muted or archived.
    pub fn badge(&self, chats: &[Chat]) -> u32 {
        chats.iter().filter(|c| !c.archived && unread(c) && !self.muted(&c.jid)).count() as u32
    }

    /// When the next reminder comes due after `now`.
    pub fn next_due(&self, now: i64) -> Option<i64> {
        self.snoozed.values().copied().chain(self.saved.iter().filter_map(|m| m.remind)).filter(|at| *at > now).min()
    }

    /// Whether `hour` of the day falls in the quiet hours.
    pub fn quiet_at(&self, hour: u32) -> bool {
        match self.quiet {
            Some((from, to)) if from <= to => (from..to).contains(&hour),
            Some((from, to)) => hour >= from || hour < to,
            None => false,
        }
    }

    /// Whether `text` holds one of the watched words, as a whole word.
    pub fn watched(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        !self.keywords.is_empty() && text.split(|c: char| !c.is_alphanumeric()).any(|w| self.keywords.contains(w))
    }

    /// Whether a message in chat `jid` posts a notification at `hour`. Quiet hours silence
    /// everything. A muted chat still rings when the message calls for the user by name
    /// (`mention`) or holds a watched word.
    pub fn rings(&self, jid: &str, mention: bool, text: &str, hour: u32) -> bool {
        !self.quiet_at(hour) && (!self.muted(jid) || mention || self.watched(text))
    }

    /// Whether the user asked something in chat `c` and has had no answer for a day. It stops
    /// counting after two weeks, or once the chat is marked as handled.
    pub fn unanswered(&self, c: &Chat, now: i64) -> bool {
        const DAY: i64 = 24 * 60 * 60;
        let age = now - c.last_ts;
        c.last_from_me && !c.archived && !c.jid.ends_with("@g.us") && c.last_kind.is_empty() && c.last_text.contains('?')
            && (DAY..14 * DAY).contains(&age)
            && self.handled.get(&c.jid).is_none_or(|at| c.last_ts > *at)
    }

    pub fn is_saved(&self, jid: &str, id: &str) -> bool {
        self.saved.iter().any(|m| m.jid == jid && m.id == id)
    }

    /// Keeps a message, or lets go of one already kept. Whether it's kept now.
    pub fn toggle_saved(&mut self, m: Saved) -> bool {
        let n = self.saved.len();
        self.saved.retain(|have| !(have.jid == m.jid && have.id == m.id));
        if self.saved.len() < n {
            return false;
        }
        self.saved.insert(0, m);
        true
    }

    /// Keeps a message and brings it up again at `at`.
    pub fn remind_saved(&mut self, mut m: Saved, at: i64) {
        self.saved.retain(|have| !(have.jid == m.jid && have.id == m.id));
        m.remind = Some(at);
        self.saved.insert(0, m);
    }

    /// The kept messages whose reminder came due by `now`, which is then done.
    pub fn take_due_saved(&mut self, now: i64) -> Vec<Saved> {
        let mut due = Vec::new();
        for m in &mut self.saved {
            if m.remind.is_some_and(|at| at <= now) {
                m.remind = None;
                due.push(m.clone());
            }
        }
        due
    }

    pub fn toggle_mute(&mut self, jid: &str) -> bool {
        let on = !self.muted.remove(jid);
        if on {
            self.muted.insert(jid.to_owned());
        }
        on
    }

    pub fn snooze(&mut self, jid: &str, until: i64) {
        self.snoozed.insert(jid.to_owned(), until);
        self.handled.remove(jid);
    }

    /// Marks chat `c` as handled, which also ends its reminder.
    pub fn handle(&mut self, c: &Chat) {
        self.snoozed.remove(&c.jid);
        self.handled.insert(c.jid.clone(), c.last_ts);
    }

    /// The user answered or opened chat `jid`: a reminder that came due has done its work.
    pub fn seen(&mut self, jid: &str, now: i64) -> bool {
        self.due(jid, now) && self.snoozed.remove(jid).is_some()
    }

    /// Drops what no longer says anything: chats that are gone, and marks a newer message
    /// overtook. Whether something was dropped.
    pub fn sweep(&mut self, chats: &[Chat]) -> bool {
        let before = (self.muted.len(), self.snoozed.len(), self.handled.len());
        let last: BTreeMap<&str, i64> = chats.iter().map(|c| (c.jid.as_str(), c.last_ts)).collect();
        self.handled.retain(|jid, at| last.get(jid.as_str()).is_some_and(|ts| ts <= at));
        before != (self.muted.len(), self.snoozed.len(), self.handled.len())
    }

    /// The saved reply for "/word", when the composer holds only that.
    pub fn snippet(&self, typed: &str) -> Option<&str> {
        let word = typed.trim().strip_prefix('/')?;
        self.snippets.get(&word.to_lowercase()).map(String::as_str)
    }

    /// Saved replies whose word starts with what's typed after "/", for the picker.
    pub fn snippet_matches(&self, typed: &str) -> Vec<(&str, &str)> {
        let Some(word) = typed.strip_prefix('/').filter(|w| !w.contains(char::is_whitespace)) else { return Vec::new() };
        let word = word.to_lowercase();
        self.snippets.iter().filter(|(k, _)| k.starts_with(&word)).map(|(k, v)| (k.as_str(), v.as_str())).take(6).collect()
    }
}

/// A reminder the user set: for a whole chat, or for one of its messages (`id`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reminder {
    pub jid: String,
    pub id: Option<String>,
    /// The message's line, or "" for a chat.
    pub line: String,
    pub at: i64,
    /// Its time has come and the chat wasn't opened since.
    pub due: bool,
}

impl Local {
    /// Every reminder, the due ones first, then soonest first.
    pub fn reminders(&self, now: i64) -> Vec<Reminder> {
        let chats = self.snoozed.iter().map(|(jid, at)| Reminder { jid: jid.clone(), id: None, line: String::new(), at: *at, due: *at <= now });
        let msgs = self.saved.iter().filter_map(|m| m.remind.map(|at| Reminder { jid: m.jid.clone(), id: Some(m.id.clone()), line: m.line.clone(), at, due: false }));
        let mut all: Vec<Reminder> = chats.chain(msgs).collect();
        all.sort_by_key(|r| (!r.due, r.at));
        all
    }

    /// Drops a reminder. A message stays saved.
    pub fn cancel_reminder(&mut self, r: &Reminder) {
        match &r.id {
            None => {
                self.snoozed.remove(&r.jid);
            }
            Some(id) => self.saved.iter_mut().filter(|m| m.jid == r.jid && m.id == *id).for_each(|m| m.remind = None),
        }
    }
}

impl Local {
    /// Carries out an agent's request. `last_ts` is the time of the chat's last message, which
    /// marking it as handled needs. The error is a sentence for the agent.
    pub fn apply_agent(&mut self, r: &LocalReq, last_ts: Option<i64>) -> Result<(), String> {
        let msg = || Saved { jid: r.jid.clone(), id: r.id.clone(), chat: r.name.clone(), line: r.line.clone(), ts: r.ts, remind: None };
        let about_msg = !r.id.is_empty();
        match r.op.as_str() {
            "mute" | "unmute" => {
                if self.muted(&r.jid) != (r.op == "mute") {
                    self.toggle_mute(&r.jid);
                }
            }
            "mark_handled" => {
                let ts = last_ts.ok_or("That chat isn't in Keely's list yet")?;
                self.handle(&Chat { jid: r.jid.clone(), last_ts: ts, ..Default::default() });
            }
            "remind" if about_msg => self.remind_saved(msg(), r.at),
            "remind" => self.snooze(&r.jid, r.at),
            "clear_reminder" if about_msg => self.cancel_reminder(&Reminder { jid: r.jid.clone(), id: Some(r.id.clone()), line: String::new(), at: 0, due: false }),
            "clear_reminder" => {
                self.snoozed.remove(&r.jid);
            }
            "save" | "unsave" if about_msg => {
                if self.is_saved(&r.jid, &r.id) != (r.op == "save") {
                    self.toggle_saved(msg());
                }
            }
            op => return Err(format!("Keely can't {op} here")),
        }
        Ok(())
    }
}

/// What a line typed in the composer asks of Keely, instead of being sent.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    /// "/+word text" saves `text` as the reply "/word".
    Save(String, String),
    /// "/-word" forgets the reply "/word".
    Remove(String),
    /// "/watch word": it rings even in a muted chat.
    Watch(String),
    /// "/unwatch word".
    Unwatch(String),
    /// "/quiet 22-7" sets the hours without notifications; "/quiet off" ends them.
    Quiet(Option<(u32, u32)>),
    /// "/undo on" holds a sent message for a moment; "/undo off" sends at once.
    Undo(bool),
}

pub fn typed(line: &str) -> Option<Typed> {
    let t = line.trim();
    let word = |w: &str| (!w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')).then(|| w.to_lowercase());
    if let Some(rest) = t.strip_prefix("/+") {
        let (w, text) = rest.split_once(char::is_whitespace)?;
        let text = text.trim();
        return word(w).filter(|_| !text.is_empty()).map(|w| Typed::Save(w, text.to_owned()));
    }
    if let Some(rest) = t.strip_prefix("/-") {
        return word(rest).map(Typed::Remove);
    }
    let (cmd, arg) = t.strip_prefix('/')?.split_once(char::is_whitespace)?;
    let arg = arg.trim();
    match cmd {
        "watch" => word(arg).map(Typed::Watch),
        "unwatch" => word(arg).map(Typed::Unwatch),
        "quiet" if arg == "off" => Some(Typed::Quiet(None)),
        "quiet" => {
            let (from, to) = arg.split_once('-')?;
            let hour = |h: &str| h.trim().parse::<u32>().ok().filter(|h| *h < 24);
            Some(Typed::Quiet(Some((hour(from)?, hour(to)?)))).filter(|q| !matches!(q, Typed::Quiet(Some((a, b))) if a == b))
        }
        "undo" if arg == "on" => Some(Typed::Undo(true)),
        "undo" if arg == "off" => Some(Typed::Undo(false)),
        _ => None,
    }
}

/// The times a reminder offers, as (key, label).
pub const SNOOZES: [(&str, &str); 5] = [("1", "In 1 hour"), ("3", "In 3 hours"), ("e", "This evening"), ("t", "Tomorrow morning"), ("w", "Monday morning")];

/// When the reminder picked by `key` comes due. This evening is 19.00, or tomorrow's once that
/// has passed; mornings are 08.00.
pub fn snooze_at(key: char, now: DateTime<Tz>) -> Option<i64> {
    let at = |days: i64, hour: u32| {
        let day = now.date_naive() + Duration::days(days);
        Tz.from_local_datetime(&day.and_time(NaiveTime::from_hms_opt(hour, 0, 0)?)).earliest()
    };
    let t = match key {
        '1' => now + Duration::hours(1),
        '3' => now + Duration::hours(3),
        'e' => at(0, 19).filter(|t| *t > now).or_else(|| at(1, 19))?,
        't' => at(1, 8)?,
        'w' => at((7 - now.weekday().num_days_from_monday() as i64 - 1).rem_euclid(7) + 1, 8)?,
        _ => return None,
    };
    Some(t.timestamp())
}

/// A local file. What is missing or broken is empty.
pub fn load(path: &Path) -> Local {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(path: &Path, local: &Local) -> std::io::Result<()> {
    crate::settings::replace(path, &serde_json::to_string_pretty(local)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(jid: &str, last_ts: i64, needs_reply: bool, unread: u32) -> Chat {
        Chat { jid: jid.into(), last_ts, needs_reply, unread, ..Default::default() }
    }

    #[test]
    fn a_handled_chat_waits_again_only_after_a_newer_message() {
        let mut l = Local::default();
        let c = chat("a", 100, true, 0);
        assert!(l.waiting(&c, 200));
        l.handle(&c);
        assert!(!l.waiting(&c, 200));
        assert!(l.waiting(&chat("a", 150, true, 0), 200), "a newer message reopens it");
        assert!(l.sweep(&[chat("a", 150, true, 0)]), "the overtaken mark is dropped");
        assert!(l.handled.is_empty());
    }

    #[test]
    fn a_snoozed_chat_hides_then_comes_back_even_without_a_question() {
        let mut l = Local::default();
        let c = chat("a", 100, true, 0);
        l.snooze("a", 500);
        assert!(!l.waiting(&c, 400) && l.snoozed_until("a", 400) == Some(500));
        assert!(l.waiting(&chat("a", 100, false, 0), 500), "the reminder itself makes it wait");
        assert_eq!(l.next_due(400), Some(500));
        assert!(l.seen("a", 600) && !l.waiting(&chat("a", 100, false, 0), 600));
    }

    #[test]
    fn filters_and_the_badge_leave_muted_and_archived_chats_out() {
        let mut l = Local::default();
        let chats = [chat("a", 1, false, 2), chat("b@g.us", 1, false, 3), Chat { archived: true, ..chat("c", 1, true, 1) }];
        l.toggle_mute("b@g.us");
        assert_eq!(l.badge(&chats), 1);
        assert_eq!(l.count(Filter::Unread, &chats, 0), 2, "a muted chat is still unread");
        assert_eq!(l.count(Filter::Groups, &chats, 0), 1);
        assert_eq!(l.count(Filter::Reply, &chats, 0), 0, "archived chats don't wait");
        assert!(!l.toggle_mute("b@g.us") && l.badge(&chats) == 2);
        assert_eq!(Filter::Mentions.step(1), Filter::All);
        assert_eq!(Filter::All.step(-1), Filter::Mentions);
    }

    #[test]
    fn reminders_land_on_whole_hours() {
        // Wednesday 16 Dec 2026, 20:30.
        let now = Tz.with_ymd_and_hms(2026, 12, 16, 20, 30, 0).unwrap();
        let at = |k| Tz.timestamp_opt(snooze_at(k, now).unwrap(), 0).unwrap();
        assert_eq!((at('e').day(), at('e').format("%H:%M").to_string()), (17, "19:00".into()), "19.00 has passed today");
        assert_eq!((at('t').day(), at('t').format("%H:%M").to_string()), (17, "08:00".into()));
        assert_eq!((at('w').day(), at('w').weekday()), (21, chrono::Weekday::Mon));
        assert_eq!(snooze_at('1', now), Some(now.timestamp() + 3600));
        assert_eq!(snooze_at('x', now), None);
    }

    #[test]
    fn a_snippet_is_found_by_its_word() {
        let mut l = Local::default();
        l.snippets.insert("pagi".into(), "pagi mas, izin update ya".into());
        assert_eq!(l.snippet(" /Pagi "), Some("pagi mas, izin update ya"));
        assert_eq!(l.snippet("/pagi dong"), None);
        assert_eq!(l.snippet_matches("/pa").len(), 1);
        assert!(l.snippet_matches("pa").is_empty() && l.snippet_matches("/pa gi").is_empty());
        assert_eq!(typed("/+Pagi pagi mas,\nizin update"), Some(Typed::Save("pagi".into(), "pagi mas,\nizin update".into())));
        assert_eq!(typed("/-pagi"), Some(Typed::Remove("pagi".into())));
        assert_eq!(typed("/watch Invoice"), Some(Typed::Watch("invoice".into())));
        assert_eq!(typed("/quiet 22-7"), Some(Typed::Quiet(Some((22, 7)))));
        assert_eq!(typed("/quiet off"), Some(Typed::Quiet(None)));
        assert_eq!(typed("/undo off"), Some(Typed::Undo(false)));
        for t in ["/+pagi", "/+ x", "/pagi", "/-", "/+a/b c", "/quiet 25-7", "/quiet 7-7", "/watch", "/watch dua kata", "/undo maybe", "/pagi dong ya"] {
            assert_eq!(typed(t), None, "{t:?}");
        }
    }

    #[test]
    fn a_mention_or_a_watched_word_rings_through_a_mute_but_not_through_quiet_hours() {
        let mut l = Local::default();
        l.toggle_mute("g");
        l.keywords.insert("invoice".into());
        assert!(!l.rings("g", false, "halo semua", 10));
        assert!(l.rings("g", true, "halo", 10));
        assert!(l.rings("g", false, "Invoice-nya mana?", 10));
        assert!(!l.rings("g", false, "invoices", 10), "only the whole word");
        assert!(l.rings("other", false, "halo", 10));
        l.quiet = Some((22, 7));
        assert!(!l.rings("g", true, "halo", 23) && !l.rings("other", false, "halo", 3));
        assert!(l.rings("other", false, "halo", 7) && l.rings("other", false, "halo", 21));
        l.quiet = Some((12, 14));
        assert!(l.quiet_at(13) && !l.quiet_at(14));
    }

    #[test]
    fn a_question_without_an_answer_for_a_day_is_followed_up() {
        const DAY: i64 = 86_400;
        let now = 100 * DAY;
        let asked = |ago: i64, text: &str| Chat { jid: "a".into(), last_from_me: true, last_ts: now - ago, last_text: text.into(), ..Default::default() };
        let mut l = Local::default();
        assert!(l.unanswered(&asked(2 * DAY, "sudah dicek kah mas?"), now));
        assert!(!l.unanswered(&asked(3600, "sudah dicek kah mas?"), now), "too soon");
        assert!(!l.unanswered(&asked(2 * DAY, "siap, noted"), now), "nothing was asked");
        assert!(!l.unanswered(&asked(20 * DAY, "sudah?"), now), "too old to chase");
        assert!(!l.unanswered(&Chat { last_from_me: false, ..asked(2 * DAY, "sudah?") }, now));
        l.handle(&asked(2 * DAY, "sudah?"));
        assert!(!l.unanswered(&asked(2 * DAY, "sudah?"), now));
    }

    #[test]
    fn a_message_is_kept_once_and_its_reminder_fires_once() {
        let mut l = Local::default();
        let m = |id: &str| Saved { jid: "a".into(), id: id.into(), line: "cek".into(), ..Default::default() };
        assert!(l.toggle_saved(m("1")) && l.is_saved("a", "1"));
        l.remind_saved(m("1"), 500);
        assert_eq!((l.saved.len(), l.next_due(100)), (1, Some(500)));
        assert!(l.take_due_saved(400).is_empty());
        assert_eq!(l.take_due_saved(500).len(), 1);
        assert!(l.take_due_saved(600).is_empty() && l.is_saved("a", "1"), "it stays kept after its reminder");
        assert!(!l.toggle_saved(m("1")) && l.saved.is_empty());
    }

    #[test]
    fn reminders_list_the_due_first_and_cancel_alone() {
        let mut l = Local::default();
        l.snooze("a", 900);
        l.snooze("b", 100);
        l.remind_saved(Saved { jid: "c".into(), id: "m".into(), line: "cek".into(), ..Default::default() }, 500);
        let all = l.reminders(200);
        assert_eq!(all.iter().map(|r| (r.jid.as_str(), r.due)).collect::<Vec<_>>(), [("b", true), ("c", false), ("a", false)]);
        l.cancel_reminder(&all[1]);
        assert!(l.is_saved("c", "m") && l.reminders(200).len() == 2, "the message stays saved");
        l.cancel_reminder(&all[0]);
        assert!(!l.snoozed.contains_key("b"));
    }

    #[test]
    fn an_agent_sets_what_it_asks_for_whatever_was_there() {
        let mut l = Local::default();
        let req = |op: &str, id: &str, at: i64| LocalReq { op: op.into(), jid: "a".into(), id: id.into(), line: "cek".into(), at, ..Default::default() };
        for _ in 0..2 {
            l.apply_agent(&req("mute", "", 0), None).unwrap();
        }
        assert!(l.muted("a"), "mute twice stays muted");
        l.apply_agent(&req("unmute", "", 0), None).unwrap();
        assert!(!l.muted("a"));
        l.apply_agent(&req("remind", "m", 500), None).unwrap();
        l.apply_agent(&req("remind", "", 900), None).unwrap();
        assert!(l.is_saved("a", "m") && l.saved[0].remind == Some(500) && l.snoozed["a"] == 900);
        l.apply_agent(&req("clear_reminder", "m", 0), None).unwrap();
        l.apply_agent(&req("clear_reminder", "", 0), None).unwrap();
        assert!(l.saved[0].remind.is_none() && l.snoozed.is_empty() && l.is_saved("a", "m"));
        l.apply_agent(&req("save", "m", 0), None).unwrap();
        assert_eq!(l.saved.len(), 1, "save twice keeps one");
        l.apply_agent(&req("unsave", "m", 0), None).unwrap();
        assert!(l.saved.is_empty());
        assert!(l.apply_agent(&req("mark_handled", "", 0), None).is_err(), "a chat Keely doesn't list");
        l.apply_agent(&req("mark_handled", "", 0), Some(70)).unwrap();
        assert_eq!(l.handled["a"], 70);
        assert!(l.apply_agent(&req("delete", "", 0), None).is_err());
    }

    #[test]
    fn a_broken_file_is_empty_and_a_saved_one_reads_back() {
        let dir = std::env::temp_dir().join(format!("keely-local-{}", std::process::id()));
        let path = dir.join("local.json");
        assert_eq!(load(&path), Local::default());
        let mut l = Local::default();
        l.toggle_mute("a");
        l.snooze("b", 9);
        save(&path, &l).unwrap();
        assert_eq!(load(&path), l);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(load(&path), Local::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
