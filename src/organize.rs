//! Carries out what `local` decides: mutes, reminders, handled chats, the list's filter, saved
//! replies and the number on the app's icon. It loads and saves `local.json`.

use std::time::{Duration, Instant};

use rune::Tx;

use crate::local::{self, Filter, Held, Typed};
use crate::{Pane, State, format};

/// How long a sent message waits, so it can be taken back.
pub const UNDO_FOR: Duration = Duration::from_secs(5);
/// Two Enters this close together send the waiting message at once.
pub const DOUBLE_ENTER: Duration = Duration::from_millis(400);

/// Whether an Enter at `now` follows the one at `prev` closely enough to be a double Enter.
pub fn is_double_enter(prev: Option<Instant>, now: Instant) -> bool {
    prev.is_some_and(|p| now.saturating_duration_since(p) < DOUBLE_ENTER)
}
/// How often the bar of a held message redraws while it runs down.
const HELD_FRAME: Duration = Duration::from_millis(33);

/// The hour of the day now, for the quiet hours.
pub fn hour() -> u32 {
    use chrono::Timelike;
    chrono::Local::now().hour()
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl State {
    /// Reads what was saved, at start.
    pub fn load_local(&mut self, path: std::path::PathBuf, tx: &mut Tx) {
        self.local = local::load(&path);
        self.local_path = Some(path);
        self.local_rev += 1;
        self.watch_reminders(tx);
        // A message still held when the app closed was never sent: it comes back as a draft.
        let unsent = std::mem::take(&mut self.local.outbox);
        if !unsent.is_empty() {
            for h in unsent {
                let mut c = self.drafts.remove(&h.jid).unwrap_or_default();
                c.text = if c.text.trim().is_empty() { h.text } else { format!("{}\n{}", h.text, c.text) };
                c.reply = c.reply.or(Some(h.reply).filter(|r| !r.is_empty()));
                c.tagged.extend(h.mentions);
                self.keep_draft(h.jid, c);
            }
            self.organised(tx);
            self.notify("A message wasn't sent. It's back as a draft", tx);
        }
    }

    /// After any change: redraws what reads it, saves it, and keeps the badge and the next
    /// reminder in step.
    pub fn organised(&mut self, tx: &mut Tx) {
        self.local_rev += 1;
        self.cursor = self.cursor.min(self.visible().len().saturating_sub(1));
        if let Some(path) = &self.local_path
            && local::save(path, &self.local).is_err()
        {
            self.notify("Couldn't save the change", tx);
        }
        self.refresh_badge();
        self.watch_reminders(tx);
    }

    fn save_local(&mut self, tx: &mut Tx) {
        if let Some(path) = &self.local_path
            && local::save(path, &self.local).is_err()
        {
            self.notify("Couldn't save the change", tx);
        }
    }

    /// Asks for a frame when the next reminder comes due.
    fn watch_reminders(&mut self, tx: &mut Tx) {
        self.next_due = self.local.next_due(now());
        if let Some(at) = self.next_due {
            tx.wake_after(Duration::from_secs((at - now()).max(1) as u64));
        }
    }

    /// Runs each frame: a reminder that came due shows its chat as waiting, and says so.
    pub fn check_reminders(&mut self, tx: &mut Tx) -> bool {
        let t = now();
        if self.next_due.is_none_or(|at| at > t) {
            return false;
        }
        for m in self.local.take_due_saved(t) {
            let name = self.chat(&m.jid).map_or(format::name(&m.chat, self.sensor), |c| format::name(&c.name, self.sensor));
            crate::notify::remind(&m.jid, &name);
            self.notify(format!("Reminder: {name}"), tx);
            self.save_local(tx);
        }
        let due: Vec<String> = self.local.snoozed.iter().filter(|(_, at)| **at <= t && **at >= self.next_due.unwrap_or(t)).map(|(j, _)| j.clone()).collect();
        for jid in due {
            let name = self.chat(&jid).map(|c| format::name(&c.name, self.sensor)).unwrap_or_default();
            if !self.focused || !self.is_open(&jid) {
                crate::notify::remind(&jid, &name);
            }
            self.notify(format!("Reminder: {name}"), tx);
        }
        self.local_rev += 1;
        self.watch_reminders(tx);
        true
    }

    /// The number on the app's icon.
    pub fn refresh_badge(&mut self) {
        let n = self.local.badge(&self.chats);
        if std::mem::replace(&mut self.badge, n) != n {
            // Not every platform has one, and tests have no app: nothing to do about either.
            let _ = rune::taskbar::set_badge(Some(rune::taskbar::AppBadge::Count(n)));
        }
    }

    /// The chat the organising keys act on: the one under the list's cursor, else the open one.
    pub fn target_chat(&self) -> Option<String> {
        match self.pane {
            Pane::List if !self.sched_view && !self.themes.open && self.shelf.is_none() => self.cursor_chat().map(|(jid, _)| jid),
            _ => self.open.as_ref().map(|o| o.jid.clone()),
        }
    }

    pub fn toggle_mute(&mut self, jid: &str, tx: &mut Tx) {
        let on = self.local.toggle_mute(jid);
        self.organised(tx);
        self.notify(if on { "Muted" } else { "Unmuted" }, tx);
    }

    /// Puts chat `jid` aside until the time `key` names (see `local::SNOOZES`).
    pub fn snooze(&mut self, jid: &str, key: char, tx: &mut Tx) {
        let Some(at) = local::snooze_at(key, chrono::Local::now()) else { return };
        self.local.snooze(jid, at);
        self.organised(tx);
        self.notify(format!("Reminder {}", crate::fmt::when(at)), tx);
    }

    /// Marks chat `jid` as handled: it stops waiting for a reply until a newer message comes.
    pub fn mark_handled(&mut self, jid: &str, tx: &mut Tx) {
        let Some(c) = self.chat(&jid).cloned() else { return };
        self.local.handle(&c);
        self.organised(tx);
        self.notify("Marked as handled", tx);
    }

    /// The chat was opened: a reminder that came due has done its work.
    pub fn chat_seen(&mut self, jid: &str, tx: &mut Tx) {
        // Both must run: opening the chat answers a mention and a reminder alike.
        let mentioned = self.local.mentioned.remove(jid);
        if self.local.seen(jid, now()) || mentioned {
            self.organised(tx);
        }
    }

    /// The chat list changed: marks a newer message overtook are dropped.
    pub fn chats_changed(&mut self, tx: &mut Tx) {
        if self.local.sweep(&self.chats) {
            self.organised(tx);
        } else {
            self.refresh_badge();
        }
    }

    pub fn set_filter(&mut self, f: Filter) {
        self.filter = f;
        self.close_shelf();
        self.archived_view = false;
        self.sched_view = false;
        self.themes.open = false;
        self.cursor = 0;
        self.pane = Pane::List;
    }

    /// Runs what a line typed in the composer asks of Keely ("/+word text", "/watch word",
    /// "/quiet 22-7", "/undo off"). Whether the draft was such a line.
    pub fn run_typed(&mut self, tx: &mut Tx) -> bool {
        let Some(typed) = local::typed(&self.draft.text) else { return false };
        let said = match typed {
            Typed::Save(word, text) => {
                self.local.snippets.insert(word.clone(), text);
                format!("Saved /{word}")
            }
            Typed::Remove(word) if self.local.snippets.remove(&word).is_some() => format!("Removed /{word}"),
            Typed::Remove(word) => format!("No saved reply /{word}"),
            Typed::Watch(word) => {
                self.local.keywords.insert(word.clone());
                format!("Watching \"{word}\"")
            }
            Typed::Unwatch(word) if self.local.keywords.remove(&word) => format!("No longer watching \"{word}\""),
            Typed::Unwatch(word) => format!("\"{word}\" wasn't watched"),
            Typed::Quiet(Some((from, to))) => {
                self.local.quiet = Some((from, to));
                format!("Quiet from {from:02}.00 to {to:02}.00")
            }
            Typed::Quiet(None) => {
                self.local.quiet = None;
                "Quiet hours off".to_owned()
            }
            Typed::Undo(on) => {
                self.local.no_undo = !on;
                if on { "Sent messages wait 5 seconds".to_owned() } else { "Messages send at once".to_owned() }
            }
        };
        self.draft.clear();
        self.organised(tx);
        self.notify(said, tx);
        true
    }

    /// Runs an agent's request to change what Keely keeps, and answers it.
    pub fn agent_local(&mut self, req: crate::bridge::LocalReq, tx: &mut Tx) {
        let last = self.chat(&req.jid).map(|c| c.last_ts);
        let error = match self.local.apply_agent(&req, last) {
            Ok(()) => {
                self.organised(tx);
                String::new()
            }
            Err(e) => e,
        };
        self.send(crate::bridge::Command::LocalDone { id: req.req, error });
    }

    /// A message arrived that calls for the user by name, in a chat they aren't reading.
    pub fn mentioned(&mut self, jid: &str, tx: &mut Tx) {
        if self.local.mentioned.insert(jid.to_owned()) {
            self.organised(tx);
        }
    }

    /// Sends a text message, after a moment in which it can be taken back. With that turned
    /// off it goes at once.
    pub fn send_text(&mut self, held: Held, tx: &mut Tx) {
        self.flush_held(tx);
        if self.local.no_undo {
            return self.deliver(held);
        }
        // The Enter that sent it can start a double Enter.
        self.last_enter = Some(Instant::now());
        self.local.outbox = vec![held.clone()];
        self.save_local(tx);
        self.held = Some((held, Instant::now() + UNDO_FOR));
        tx.wake_after(UNDO_FOR);
    }

    fn deliver(&mut self, h: Held) {
        self.send(crate::bridge::Command::Send { jid: h.jid, text: h.text, reply: h.reply, mentions: h.mentions, link: h.link });
    }

    /// Sends the held message now: its moment passed, or something else is about to be sent
    /// after it.
    pub fn flush_held(&mut self, tx: &mut Tx) {
        let Some((h, _)) = self.held.take() else { return };
        self.deliver(h);
        self.local.outbox.clear();
        self.save_local(tx);
    }

    /// Runs each frame: the held message goes once its moment has passed.
    pub fn tick_held(&mut self, tx: &mut Tx) -> bool {
        let Some((_, at)) = &self.held else { return false };
        if Instant::now() < *at {
            // The bar under the held message runs down: a frame at a time, for these 5 seconds only.
            tx.wake_after(HELD_FRAME);
            return true;
        }
        self.flush_held(tx);
        true
    }

    /// Takes the held message back into its chat's composer. Whether there was one.
    pub fn undo_send(&mut self, tx: &mut Tx) -> bool {
        let Some((h, _)) = self.held.take() else { return false };
        self.local.outbox.clear();
        self.save_local(tx);
        if self.is_open(&h.jid) {
            let text = if self.draft.text.trim().is_empty() { h.text } else { format!("{}\n{}", h.text, self.draft.text) };
            let end = text.len();
            self.draft.replace_text(text);
            self.draft.set_caret(end);
            self.reply = self.reply.take().or(Some(h.reply).filter(|r| !r.is_empty()));
            self.tagged.extend(h.mentions);
            self.insert_composer(tx);
        } else {
            let mut c = self.drafts.remove(&h.jid).unwrap_or_default();
            c.text = if c.text.trim().is_empty() { h.text } else { format!("{}\n{}", h.text, c.text) };
            c.reply = c.reply.or(Some(h.reply).filter(|r| !r.is_empty()));
            c.tagged.extend(h.mentions);
            self.keep_draft(h.jid, c);
        }
        self.notify("Not sent", tx);
        true
    }

    /// Saved replies matching the "/word" the composer holds, for the picker.
    pub fn snippet_matches(&self) -> Vec<(&str, &str)> {
        if self.snippet_off || self.mode != crate::Mode::Insert || self.pane != Pane::Chat || self.editing.is_some() {
            return Vec::new();
        }
        self.local.snippet_matches(&self.draft.text)
    }

    /// Puts the highlighted saved reply in the composer.
    pub fn pick_snippet(&mut self) -> bool {
        let Some(text) = self.snippet_matches().get(self.mention_cursor).map(|(_, t)| (*t).to_owned()) else { return false };
        let end = text.len();
        self.draft.replace_text(text);
        self.draft.set_caret(end);
        self.mention_cursor = 0;
        true
    }
}
