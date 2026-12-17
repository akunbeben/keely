//! Finding things past what's on screen: messages by their text, contacts to start a chat with,
//! older pages of the open chat, and a jump to a message far back.

use std::time::{Duration, Instant};

use rune::{Color, El, Tx, col, el, row, text};

use crate::bridge::{Chat, Command, Hit, Member, Msg};
use crate::theme::{Pal, ty};
use crate::ui::{avatar_el, avatar_pic, chat_pic};
use crate::{Mode, Pane, State, fmt, format};

/// How long the search waits after the last key before asking the archive.
const SEARCH_AFTER: Duration = Duration::from_millis(220);
/// The fewest letters a message search takes.
const MIN_QUERY: usize = 2;
const CONTACT_ROWS: usize = 6;

/// How far back the open chat is loaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Older {
    /// There may be more to load.
    #[default]
    Idle,
    Loading,
    /// The first message of the chat is loaded.
    End,
}

/// A row the search adds below the matching chats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    /// A contact without a chat yet, by its place in the address book.
    Contact(usize),
    /// A message found, by its place in the results.
    Hit(usize),
}

/// The contacts a search offers: those whose name or number matches and who have no chat yet,
/// which the chat list would already show.
pub fn contacts_for(query: &str, contacts: &[Member], chats: &[Chat]) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.chars().count() < MIN_QUERY {
        return Vec::new();
    }
    let digits: String = q.chars().filter(char::is_ascii_digit).collect();
    let have: std::collections::HashSet<&str> = chats.iter().map(|c| c.jid.as_str()).collect();
    contacts.iter().enumerate()
        .filter(|(_, c)| c.name.to_lowercase().contains(&q) || (digits.len() >= 3 && c.jid.contains(&digits)))
        .filter(|(_, c)| !have.contains(c.jid.as_str()))
        .map(|(i, _)| i)
        .take(CONTACT_ROWS)
        .collect()
}

/// One line of a found message, with who wrote it in a group.
fn hit_line(h: &Hit) -> String {
    let body = if h.msg.kind == "document" && !h.msg.caption.is_empty() { h.msg.caption.replace('\n', " ") } else { h.msg.line() };
    match (h.msg.from_me, h.msg.sender_name.is_empty()) {
        (true, _) => format!("You: {body}"),
        (false, false) => format!("{}: {body}", h.msg.sender_name),
        (false, true) => body,
    }
}

impl State {
    /// The rows below the matching chats: contacts, then messages found for what's typed.
    /// Built once per change: the view asks for each row of the list.
    pub fn extras(&self) -> std::rc::Rc<[Extra]> {
        let key = crate::cache::ExtrasKey {
            query: self.search.text.clone(),
            contacts: (self.contacts.as_ptr() as usize, self.contacts.len()),
            hits: (self.hits.as_ptr() as usize, self.hits.len()),
            hits_for: self.hits_for.clone(),
            chats_rev: self.chats_rev,
            views: (self.picking.is_some(), self.archived_view, self.sched_view, self.themes.open),
        };
        if let Some((k, v)) = &*self.caches.extras.borrow()
            && *k == key
        {
            return v.clone();
        }
        let v: std::rc::Rc<[Extra]> = self.build_extras().into();
        *self.caches.extras.borrow_mut() = Some((key, v.clone()));
        v
    }

    fn build_extras(&self) -> Vec<Extra> {
        let q = self.search.text.trim();
        if q.chars().count() < MIN_QUERY || self.archived_view || self.sched_view || self.themes.open {
            return Vec::new();
        }
        let contacts = contacts_for(q, &self.contacts, &self.chats).into_iter().map(Extra::Contact);
        // A forward picks a chat, not a message.
        let hits = if self.hits_for == q && self.picking.is_none() { self.hits.len() } else { 0 };
        contacts.chain((0..hits).map(Extra::Hit)).collect()
    }

    /// Rows of the chat list with what a search adds.
    pub fn list_len(&self) -> usize {
        self.visible().len() + self.extras().len()
    }

    /// The search text changed: results for the old text go, and a search for the new one
    /// starts once typing pauses.
    pub fn search_changed(&mut self, tx: &mut Tx) {
        self.cursor = 0;
        self.search_since = Some(Instant::now());
        self.search_due = Some(Instant::now() + SEARCH_AFTER);
        tx.wake_after(SEARCH_AFTER);
        if self.contacts.is_empty() {
            self.send(Command::Contacts);
        }
    }

    /// Runs each frame: asks the archive once typing has paused. Whether the view changed.
    pub fn tick_search(&mut self) -> bool {
        if self.search_due.is_none_or(|at| Instant::now() < at) {
            return false;
        }
        self.search_due = None;
        let q = self.search.text.trim().to_owned();
        if q.chars().count() < MIN_QUERY {
            self.hits.clear();
            self.hits_for.clear();
            return true;
        }
        if q != self.hits_for {
            self.send(Command::Search { text: q, jid: String::new() });
        }
        false
    }

    /// The search scene: these results, as if found for `query`.
    pub fn scene_hits(&mut self, query: &str, items: Vec<Hit>) {
        self.hits = items;
        self.hits_for = query.to_owned();
    }

    pub fn found(&mut self, query: String, items: Vec<Hit>) {
        if query == self.search.text.trim() {
            self.hits = items;
            self.hits_for = query;
        }
    }

    /// Opens what search row `i` names: a chat with the contact, or the chat at the message found.
    pub fn open_extra(&mut self, i: usize, insert: bool, tx: &mut Tx) {
        let Some(extra) = self.extras().get(i).copied() else { return };
        match extra {
            Extra::Contact(k) => {
                let Some(c) = self.contacts.get(k).cloned() else { return };
                self.search.clear();
                self.open_chat(c.jid, c.name, insert, tx);
            }
            Extra::Hit(k) => {
                let Some(h) = self.hits.get(k).cloned() else { return };
                self.search.clear();
                self.open_chat(h.jid, h.name, false, tx);
                self.jump_to(&h.msg.id, tx);
            }
        }
    }

    /// Selects message `id` of the open chat. One further back than what's loaded is fetched
    /// with the messages around it.
    pub fn jump_to(&mut self, id: &str, tx: &mut Tx) {
        let Some(open) = &self.open else { return };
        match self.messages.iter().position(|m| m.id == id) {
            Some(i) => self.select_msg(i, tx),
            None => {
                self.jump = Some(id.to_owned());
                self.send(Command::Around { jid: open.jid.clone(), id: id.to_owned() });
            }
        }
    }

    fn select_msg(&mut self, i: usize, tx: &mut Tx) {
        self.msel = Some(i);
        // The Simple style has no resting selection; the message still scrolls into view.
        if !self.style.is_simple() {
            self.normal(Pane::Chat, tx);
            self.msel = Some(i);
        }
        if let Some(id) = self.messages.get(i).map(|m| m.id.clone()) {
            tx.scroll_center_in_instant("messages", format!("row/{id}"));
            // The eye finds it: it flashes once.
            self.flash(&id, tx);
        }
    }

    /// The messages around one asked for arrived: they take the place of what was loaded.
    pub fn around(&mut self, jid: String, id: String, messages: Vec<Msg>, newer: bool, tx: &mut Tx) {
        if !self.is_open(&jid) || self.jump.take().as_deref() != Some(id.as_str()) {
            return;
        }
        self.messages = messages;
        self.viewer = None;
        self.older = Older::Idle;
        self.detached = newer;
        self.below = 0;
        self.unread_mark = None;
        self.sync_images();
        tx.settle();
        if let Some(i) = self.messages.iter().position(|m| m.id == id) {
            self.select_msg(i, tx);
        }
    }

    /// Asks for the page before the oldest message loaded, once.
    pub fn load_older(&mut self) {
        let (Some(open), Some(first)) = (&self.open, self.messages.first()) else { return };
        if self.older != Older::Idle {
            return;
        }
        self.send(Command::Older { jid: open.jid.clone(), id: first.id.clone() });
        self.older = Older::Loading;
    }

    /// An older page arrived: it goes before what's loaded, and what was selected stays selected.
    pub fn older(&mut self, jid: String, mut page: Vec<Msg>, more: bool) {
        if !self.is_open(&jid) || self.older != Older::Loading {
            return;
        }
        self.older = if more { Older::Idle } else { Older::End };
        page.retain(|m| !self.messages.iter().any(|have| have.id == m.id));
        let n = page.len();
        if n == 0 {
            return;
        }
        page.append(&mut self.messages);
        self.messages = page;
        self.msel = self.msel.map(|i| i + n);
        if let Some(v) = &mut self.viewer {
            v.idx += n;
        }
        self.msg_range = self.msg_range.start + n..self.msg_range.end + n;
        self.sync_images();
    }

    /// Back to the newest messages after a jump far back.
    pub fn go_latest(&mut self, tx: &mut Tx) {
        self.below = 0;
        if self.detached
            && let Some(open) = &self.open
        {
            // The chat's recent messages come again, as when it opened.
            let jid = open.jid.clone();
            self.send(if self.peeking { Command::Peek { jid } } else { Command::Open { jid } });
            return;
        }
        tx.scroll_to_bottom("messages");
    }
}

/// Height of a section's title above its first row.
const HEAD_H: f32 = 32.0;
/// Height of a contact or message row.
const ROW_H: f32 = 58.0;

fn head(label: &str, p: &Pal) -> El {
    row().w_full().h(HEAD_H).px(14.0).items_end().pb(6.0).child(text(label.to_owned()).font(ty::BADGE).color(p.accent))
}

/// Whether search row `j` starts its section, so a title goes above it.
fn starts_section(extras: &[Extra], j: usize) -> bool {
    j == 0 || std::mem::discriminant(&extras[j]) != std::mem::discriminant(&extras[j - 1])
}

/// The height of search row `j`, with its section's title.
pub fn row_height(s: &State, j: usize) -> f32 {
    let extras = s.extras();
    if j < extras.len() && starts_section(&extras, j) { ROW_H + HEAD_H } else { ROW_H }
}

/// The key of search row `j` in the chat list.
pub fn row_key(s: &State, j: usize) -> String {
    match s.extras().get(j) {
        Some(Extra::Contact(k)) => s.contacts.get(*k).map_or_else(|| format!("contact/#{j}"), |c| format!("contact/{}", c.jid)),
        Some(Extra::Hit(k)) => s.hits.get(*k).map_or_else(|| format!("hit/#{j}"), |h| format!("hit/{}/{}", h.jid, h.msg.id)),
        None => format!("extra/#{j}"),
    }
}

/// What changes the search rows, for the list to build them again.
pub fn rows_version(s: &State) -> (usize, usize, &str) {
    (s.contacts.len(), s.hits.len(), s.hits_for.as_str())
}

/// Search row `j`, which the chat list shows after its `first` chats. A contact or a message
/// found, with its section's title above the first of each.
pub fn row_at(s: &State, j: usize, first: usize, p: &Pal) -> El {
    let extras = s.extras();
    let Some(extra) = extras.get(j).copied() else { return el() };
    let i = first + j;
    let cursor = s.pane == Pane::List && s.cursor == i;
    let (key, jid, name, line, stamp, pic) = match extra {
        Extra::Contact(k) => {
            let c = &s.contacts[k];
            let number = c.jid.split('@').next().map(|u| format::name(&format!("+{u}"), s.sensor)).unwrap_or_default();
            (format!("contact/{}", c.jid), c.jid.clone(), c.name.clone(), number, String::new(), None)
        }
        Extra::Hit(k) => {
            let h = &s.hits[k];
            (format!("hit/{}/{}", h.jid, h.msg.id), h.jid.clone(), h.name.clone(), hit_line(h), fmt::stamp(h.msg.ts), chat_pic(s, &h.jid))
        }
    };
    let name = format::name(&name, s.sensor);
    let shown = cursor || s.revealed(&key);
    let line = text(line).font(ty::PREVIEW).color(p.muted).truncate().grow(1.0).shrink();
    let avatar = match pic.filter(|_| shown) {
        Some(img) => avatar_pic(Some(img), &jid, &name, 40.0, p.dark),
        None => avatar_el(&jid, &name, 40.0, p.dark),
    };
    let hover = key.clone();
    let mut r = row().key(key.clone()).role("option").label(name.clone()).w_full().h(ROW_H).px(10.0).gap(12.0).center_y().radius(12.0)
        .fill(if cursor { p.hover } else { Color::TRANSPARENT })
        .hover_fill(p.hover)
        .child(avatar)
        .child(col().grow(1.0).shrink().gap(3.0)
            .child(row().w_full().gap(8.0).center_y()
                .child(text(name).font(ty::NAME).color(p.text).truncate().grow(1.0).shrink())
                .child(text(stamp).font(ty::META).color(p.faint).nowrap()))
            .child(if shown { line } else { line.blur(5.0) }))
        .on_hover_change(move |s: &mut State, on, _: &mut Tx| crate::ui::peek(s, &hover, on))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let insert = s.mode == Mode::Insert;
            s.open_visible(i, insert, tx);
        });
    if cursor {
        r = r.border(1.5, p.accent.alpha(0.55));
    }
    if !starts_section(&extras, j) {
        return r;
    }
    col().w_full().child(head(if matches!(extra, Extra::Contact(_)) { "Contacts" } else { "Messages" }, p)).child(r)
}

/// The search rows alone, when no chat matches.
pub fn rows(s: &State, p: &Pal) -> El {
    let n = s.extras().len();
    (0..n).fold(col().key("search-extras").w_full().px(8.0).pb(8.0), |list, j| list.child(row_at(s, j, 0, p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(jid: &str, name: &str) -> Member {
        Member { jid: jid.into(), name: name.into() }
    }

    #[test]
    fn contacts_without_a_chat_are_offered() {
        let contacts = [member("6281@s.whatsapp.net", "Sari Dewi"), member("6282@s.whatsapp.net", "Sari Kecil"), member("6283@s.whatsapp.net", "Budi")];
        let chats = [Chat { jid: "6282@s.whatsapp.net".into(), ..Default::default() }];
        assert_eq!(contacts_for("sari", &contacts, &chats), [0], "the one with a chat is in the list already");
        assert_eq!(contacts_for("6283", &contacts, &chats), [2]);
        assert!(contacts_for("s", &contacts, &chats).is_empty(), "one letter matches too much");
    }

    #[test]
    fn a_found_message_says_who_wrote_it() {
        let hit = |me: bool, who: &str| Hit { msg: Msg { text: "cek\nya".into(), from_me: me, sender_name: who.into(), ..Default::default() }, ..Default::default() };
        assert_eq!(hit_line(&hit(true, "")), "You: cek ya");
        assert_eq!(hit_line(&hit(false, "Ana")), "Ana: cek ya");
        assert_eq!(hit_line(&hit(false, "")), "cek ya");
    }
}
