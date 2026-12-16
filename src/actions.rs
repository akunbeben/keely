//! Message and chat actions shared by the context menus and the Vim keys.

use std::time::{SystemTime, UNIX_EPOCH};

use rune::Tx;

use crate::bridge::Command;
use crate::{Dialog, Pane, State};

/// WhatsApp's limits: edit within 15 minutes, delete for everyone within about two days.
const EDIT_FOR: i64 = 15 * 60;
const REVOKE_FOR: i64 = 2 * 24 * 60 * 60;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub enum ChatAct {
    Delete,
    Clear,
}

pub struct Confirm {
    pub act: ChatAct,
    pub jid: String,
    pub name: String,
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

    /// Selects the message that message `idx` replies to, scrolling it into view.
    pub fn jump_to_quote(&mut self, idx: usize, tx: &mut Tx) {
        let Some(id) = self.messages.get(idx).map(|m| m.quote_id.clone()).filter(|id| !id.is_empty()) else { return };
        match self.messages.iter().position(|m| m.id == id) {
            Some(i) => {
                self.normal(Pane::Chat, tx);
                self.msel = Some(i);
            }
            None => self.notify("Original message not found", tx),
        }
    }

    /// Drops a pending reply or edit. Returns whether there was one.
    pub fn cancel_compose(&mut self) -> bool {
        if self.close_schedule() {
            return true;
        }
        if !self.attachments.is_empty() {
            self.attachments.clear();
            return true;
        }
        if self.editing.take().is_some() {
            self.draft.clear();
            return true;
        }
        self.forward.take().is_some() || self.reply.take().is_some()
    }

    pub fn ask_delete_msg(&mut self, idx: usize, tx: &mut Tx) {
        // A call is WhatsApp's call log, not a message to delete.
        if self.messages.get(idx).is_none_or(|m| m.kind == "call") {
            return;
        }
        self.msel = Some(idx);
        let everyone = self.can_revoke(idx);
        self.show_dialog(Dialog::DeleteMsg { idx, everyone }, tx);
    }

    pub fn delete_msg(&mut self, idx: usize, everyone: bool, tx: &mut Tx) {
        if let (Some(jid), Some(m)) = (self.open_jid(), self.messages.get(idx)) {
            self.send(Command::Delete { jid, id: m.id.clone(), on: everyone });
        }
        self.close_dialog(tx);
    }

    /// Holds message `idx` to forward; the next chat opened takes it.
    pub fn start_forward(&mut self, idx: usize, tx: &mut Tx) {
        let (Some(from), Some(m)) = (self.open_jid(), self.messages.get(idx)) else { return };
        if m.is_event() {
            return;
        }
        self.picking = Some(crate::composer::Forward { from, id: m.id.clone(), line: m.line() });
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

    pub fn ask_chat(&mut self, act: ChatAct, jid: String, name: String, tx: &mut Tx) {
        self.show_dialog(Dialog::Confirm(Confirm { act, jid, name }), tx);
    }

    pub fn confirm(&mut self, tx: &mut Tx) {
        let Some(Dialog::Confirm(c)) = &self.dialog else { return };
        let jid = c.jid.clone();
        match c.act {
            ChatAct::Delete => {
                self.send(Command::DeleteChat { jid: jid.clone() });
                if self.is_open(&jid) {
                    self.close_chat(tx);
                    self.drafts.remove(&jid);
                    self.msg_cache.take(&jid);
                }
            }
            ChatAct::Clear => self.send(Command::ClearChat { jid }),
        }
        self.close_dialog(tx);
    }

    pub fn toggle_archived_view(&mut self) {
        self.archived_view = !self.archived_view;
        self.sched_view = false;
        self.themes.open = false;
        self.cursor = 0;
    }
}
