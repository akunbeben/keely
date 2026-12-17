//! Message and chat actions shared by the context menus and the Vim keys.

use std::time::{SystemTime, UNIX_EPOCH};

use rune::Tx;

use crate::ask::{Answer, Ask, What};
use crate::bridge::Command;
use crate::State;

/// The reactions one key away, as (key, emoji).
pub const REACTIONS: [(&str, &str); 6] = [("1", "👍"), ("2", "❤️"), ("3", "😂"), ("4", "😮"), ("5", "😢"), ("6", "🙏")];

/// WhatsApp's limits: edit within 15 minutes, delete for everyone within about two days.
const EDIT_FOR: i64 = 15 * 60;
const REVOKE_FOR: i64 = 2 * 24 * 60 * 60;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl State {
    fn open_jid(&self) -> Option<String> {
        self.open.as_ref().map(|o| o.jid.clone())
    }

    /// The chat under the list cursor.
    pub fn cursor_chat(&self) -> Option<(String, String)> {
        let c = &self.chats[*self.visible().get(self.cursor)?];
        Some((c.jid.clone(), c.name.clone()))
    }

    pub fn can_edit(&self, idx: usize) -> bool {
        self.messages.get(idx).is_some_and(|m| {
            m.from_me && matches!(m.kind.as_str(), "" | "image") && now() - m.ts < EDIT_FOR && m.status >= 0
        })
    }

    pub fn can_revoke(&self, idx: usize) -> bool {
        self.messages.get(idx).is_some_and(|m| m.from_me && !m.is_event() && now() - m.ts < REVOKE_FOR)
    }

    pub fn start_reply(&mut self, idx: usize, tx: &mut Tx) {
        let Some(m) = self.messages.get(idx) else { return };
        if m.is_event() {
            return;
        }
        if self.editing.take().is_some() {
            self.draft.clear();
        }
        self.reply = Some(m.id.clone());
        self.forward = None;
        self.msel = Some(idx);
        self.insert_composer(tx);
    }

    pub fn start_edit(&mut self, idx: usize, tx: &mut Tx) {
        if !self.can_edit(idx) {
            self.notify("Only your own messages from the last 15 minutes can be edited", tx);
            return;
        }
        let m = &self.messages[idx];
        self.editing = Some(m.id.clone());
        self.reply = None;
        self.forward = None;
        let text = m.text.clone();
        let end = text.len();
        self.draft.replace_text(text);
        self.draft.set_caret(end);
        self.msel = Some(idx);
        self.insert_composer(tx);
    }

    /// Picks message `idx` to act on with others, or lets go of it.
    pub fn toggle_mark(&mut self, idx: usize) {
        let Some(m) = self.messages.get(idx).filter(|m| !m.is_event()) else { return };
        if !self.marks.remove(&m.id) {
            self.marks.insert(m.id.clone());
        }
    }

    /// Copies the text of the picked messages, in their order, one to a line.
    pub fn copy_marks(&mut self, tx: &mut Tx) {
        let lines: Vec<&str> = self.messages.iter().filter(|m| self.marks.contains(&m.id) && !m.text.is_empty()).map(|m| m.text.as_str()).collect();
        if lines.is_empty() {
            return;
        }
        let n = lines.len();
        tx.copy(lines.join("\n"));
        self.marks.clear();
        self.notify(format!("{} copied", crate::fmt::count(n, "message", "messages")), tx);
    }

    /// Puts `emoji` under message `idx`, or takes it back when it's the one already given.
    pub fn react(&mut self, idx: usize, emoji: &str, tx: &mut Tx) {
        let (Some(jid), Some(m)) = (self.open_jid(), self.messages.get(idx)) else { return };
        if m.is_event() {
            return;
        }
        if !matches!(self.conn, crate::Conn::Ready) {
            self.notify("Not connected. The reaction wasn't sent.", tx);
            return;
        }
        self.send(Command::React { jid, id: m.id.clone(), text: emoji.to_owned() });
    }

    /// Selects the message that message `idx` replies to, scrolling it into view.
    pub fn jump_to_quote(&mut self, idx: usize, tx: &mut Tx) {
        let Some(id) = self.messages.get(idx).map(|m| m.quote_id.clone()).filter(|id| !id.is_empty()) else { return };
        self.jump_to(&id, tx);
    }

    /// Escape in the composer: closes the time picker, or drops a reply, a forward or an edit
    /// that changed nothing. Files and a changed edit stay: Escape is pressed out of habit, and
    /// those take work to bring back. Returns whether something closed.
    pub fn cancel_compose(&mut self) -> bool {
        if self.close_schedule() {
            return true;
        }
        if self.edit_unchanged() {
            self.editing = None;
            self.draft.clear();
            return true;
        }
        self.forward.take().is_some() || self.reply.take().is_some()
    }

    /// The message being edited still reads as it was sent.
    fn edit_unchanged(&self) -> bool {
        self.editing.as_ref().is_some_and(|id| self.messages.iter().any(|m| m.id == *id && m.text.trim() == self.draft.text.trim()))
    }

    /// Whether the composer holds something `cancel_compose` or `discard_compose` would drop.
    pub fn composing(&self) -> bool {
        self.scheduling || !self.attachments.is_empty() || self.editing.is_some() || self.forward.is_some() || self.reply.is_some()
    }

    /// Empties the composer of everything but a plain draft: the picker, files, an edit, a reply
    /// and a forward. Asked for by name, never by Escape. Returns whether there was something.
    pub fn discard_compose(&mut self) -> bool {
        let mut had = self.close_schedule();
        had |= !std::mem::take(&mut self.attachments).is_empty();
        if self.editing.take().is_some() {
            self.draft.clear();
            had = true;
        }
        had | self.forward.take().is_some() | self.reply.take().is_some()
    }

    pub fn ask_delete_msg(&mut self, idx: usize, tx: &mut Tx) {
        // A call is WhatsApp's call log, not a message to delete.
        let Some(m) = self.messages.get(idx).filter(|m| m.kind != "call") else { return };
        let (Some(jid), id) = (self.open_jid(), m.id.clone()) else { return };
        self.msel = Some(idx);
        // Several picked: they go from this account together, under the last of them.
        if !self.marks.is_empty() {
            let mut ids: Vec<String> = self.messages.iter().filter(|m| self.marks.contains(&m.id) && m.kind != "call").map(|m| m.id.clone()).collect();
            let Some(last) = ids.pop() else { return };
            return self.ask(Ask { what: What::DeleteMsg { everyone: false }, jid, id: last, name: String::new(), in_chat: true, more: ids }, tx);
        }
        let everyone = self.can_revoke(idx);
        self.ask(Ask { what: What::DeleteMsg { everyone }, jid, id, name: String::new(), in_chat: true, more: Vec::new() }, tx);
    }

    /// Asks before something that can't be taken back. The question shows in line.
    pub fn ask(&mut self, ask: Ask, tx: &mut Tx) {
        self.ask = Some(ask);
        self.pending.clear();
        tx.instant();
    }

    pub fn ask_chat(&mut self, what: What, jid: String, name: String, tx: &mut Tx) {
        self.ask(Ask { what, jid, id: String::new(), name, in_chat: false, more: Vec::new() }, tx);
    }

    /// Carries out the answer to the open question.
    pub fn answer(&mut self, answer: Answer, tx: &mut Tx) {
        let Some(a) = self.ask.take() else { return };
        match (a.what, answer) {
            (_, Answer::No) => {}
            (What::DeleteChat, _) => {
                self.send(Command::DeleteChat { jid: a.jid.clone() });
                if self.is_open(&a.jid) {
                    self.close_chat(tx);
                }
                self.drafts.remove(&a.jid);
                self.msg_cache.take(&a.jid);
            }
            (What::ClearChat, _) => self.send(Command::ClearChat { jid: a.jid }),
            (What::DeleteMsg { everyone }, ans) => {
                for id in a.more.into_iter().chain([a.id]) {
                    self.send(Command::Delete { jid: a.jid.clone(), id, on: everyone && ans == Answer::ForEveryone });
                }
                self.marks.clear();
            }
            (What::DeleteSched, _) => self.sched_cancel(&a.id, tx),
            (What::SendNow, _) => self.sched_send_now(&a.id, tx),
            (What::LogOut, _) => self.logout(tx),
        }
    }

    /// Holds message `idx` to forward; the next chat opened takes it.
    pub fn start_forward(&mut self, idx: usize, tx: &mut Tx) {
        let (Some(from), Some(m)) = (self.open_jid(), self.messages.get(idx)) else { return };
        if m.is_event() {
            return;
        }
        // Messages picked together go together, in their order in the chat.
        let picked: Vec<&crate::bridge::Msg> = if self.marks.is_empty() { vec![m] } else { self.messages.iter().filter(|m| self.marks.contains(&m.id) && !m.is_event()).collect() };
        let Some(first) = picked.first() else { return };
        let line = if picked.len() > 1 { crate::fmt::count(picked.len(), "message", "messages") } else { first.line() };
        self.picking = Some(crate::composer::Forward { from, id: first.id.clone(), line, more: picked[1..].iter().map(|m| m.id.clone()).collect() });
        self.marks.clear();
        self.msel = Some(idx);
        self.search.clear();
        self.cursor = 0;
        self.insert_search(tx);
    }

    /// Drops the message waiting for a chat. Whether there was one.
    pub fn cancel_pick(&mut self) -> bool {
        let had = self.picking.take().is_some();
        if had {
            self.search.clear();
        }
        had
    }

    /// Puts the message waiting for a chat in the open chat's composer. Whether it did.
    pub fn attach_forward(&mut self, tx: &mut Tx) -> bool {
        let Some(f) = self.picking.take() else { return false };
        self.search.clear();
        if !self.attachments.is_empty() || self.editing.is_some() || self.scheduling {
            self.notify("Finish the message here first", tx);
            return false;
        }
        self.reply = None;
        self.forward = Some(f);
        true
    }

    pub fn toggle_pin(&mut self, jid: &str) {
        if let Some(c) = self.chats.iter().find(|c| c.jid == jid) {
            let on = !c.pinned;
            self.send(Command::Pin { jid: jid.to_owned(), on });
        }
    }

    pub fn toggle_archive(&mut self, jid: &str, tx: &mut Tx) {
        if let Some(c) = self.chats.iter().find(|c| c.jid == jid) {
            let on = !c.archived;
            self.send(Command::Archive { jid: jid.to_owned(), on });
            self.notify(if on { "Chat archived" } else { "Chat unarchived" }, tx);
        }
    }

    pub fn toggle_read(&mut self, jid: &str) {
        if let Some(c) = self.chats.iter().find(|c| c.jid == jid) {
            let read = c.unread > 0 || c.marked_unread;
            self.send(Command::Mark { jid: jid.to_owned(), on: read });
        }
    }

    pub fn toggle_archived_view(&mut self) {
        self.archived_view = !self.archived_view;
        self.close_shelf();
        self.sched_view = false;
        self.themes.open = false;
        self.cursor = 0;
    }
}
