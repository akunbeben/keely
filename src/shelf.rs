//! Two lists the sidebar shows in place of the chats: the messages the user kept, and one chat's
//! gallery of media, documents and links. A row opens its chat at that message.

use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};

use crate::bridge::{Command, Msg};
use crate::local::Saved;
use crate::theme::{Pal, ty};
use crate::ui::{avatar_pic, chat_pic};
use crate::{Pane, State, fmt, format, icons};

/// A part of a chat's gallery, as the bridge names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Media,
    Docs,
    Links,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Media, Part::Docs, Part::Links];

    fn name(self) -> &'static str {
        match self {
            Part::Media => "media",
            Part::Docs => "docs",
            Part::Links => "links",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Part::Media => "Media",
            Part::Docs => "Docs",
            Part::Links => "Links",
        }
    }

    pub fn step(self, delta: isize) -> Part {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0) as isize;
        Self::ALL[(i + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// What the sidebar shows in place of the chats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shelf {
    Saved,
    /// Every reminder, of chats and of messages.
    Reminders,
    /// The gallery of chat `jid`.
    Gallery { jid: String, name: String, part: Part },
}

/// One line for a gallery row: a file's name, a link, or a caption.
fn gallery_line(m: &Msg, part: Part) -> String {
    match part {
        Part::Links => format::links(&m.text).into_iter().next().unwrap_or_else(|| m.line()),
        _ if m.text.is_empty() => if m.kind == "video" { "Video".into() } else { "Photo".into() },
        _ => m.line(),
    }
}

impl State {
    /// Every reminder as the views list them, built once per change or second.
    pub fn reminders(&self) -> std::rc::Rc<[crate::local::Reminder]> {
        let now = crate::organize::now();
        let key = (self.local_rev, now, self.local.snoozed.len(), self.local.saved.len());
        if let Some((k, v)) = &*self.caches.reminders.borrow()
            && *k == key
        {
            return v.clone();
        }
        let v: std::rc::Rc<[crate::local::Reminder]> = self.local.reminders(now).into();
        *self.caches.reminders.borrow_mut() = Some((key, v.clone()));
        v
    }

    pub fn shelf_len(&self) -> usize {
        match &self.shelf {
            Some(Shelf::Saved) => self.local.saved.len(),
            Some(Shelf::Reminders) => self.reminders().len(),
            Some(Shelf::Gallery { .. }) => self.gallery.len(),
            None => 0,
        }
    }

    fn show_shelf(&mut self, shelf: Option<Shelf>) {
        self.shelf = shelf;
        self.shelf_cursor = 0;
        self.archived_view = false;
        self.sched_view = false;
        self.themes.open = false;
        self.pane = Pane::List;
    }

    pub fn close_shelf(&mut self) {
        self.shelf = None;
        self.gallery.clear();
    }

    pub fn toggle_saved_view(&mut self) {
        let next = (self.shelf != Some(Shelf::Saved)).then_some(Shelf::Saved);
        self.show_shelf(next);
    }

    pub fn toggle_reminders_view(&mut self) {
        let next = (self.shelf != Some(Shelf::Reminders)).then_some(Shelf::Reminders);
        self.show_shelf(next);
    }

    /// Shows the gallery of the chat the keys act on.
    pub fn open_gallery(&mut self, tx: &mut Tx) {
        let Some(jid) = self.target_chat() else { return };
        let name = self.chat(&jid).map(|c| c.name.clone()).unwrap_or_default();
        self.show_shelf(Some(Shelf::Gallery { jid, name, part: Part::Media }));
        self.ask_gallery();
        self.normal(Pane::List, tx);
        self.pane = Pane::List;
    }

    pub fn gallery_part(&mut self, part: Part) {
        if let Some(Shelf::Gallery { part: p, .. }) = &mut self.shelf {
            *p = part;
            self.shelf_cursor = 0;
            self.gallery.clear();
            self.ask_gallery();
        }
    }

    fn ask_gallery(&mut self) {
        if let Some(Shelf::Gallery { jid, part, .. }) = &self.shelf {
            self.send(Command::Gallery { jid: jid.clone(), text: part.name().to_owned() });
        }
    }

    /// A gallery arrived, unless the sidebar has moved on.
    pub fn gallery_arrived(&mut self, jid: String, part: String, items: Vec<Msg>) {
        if matches!(&self.shelf, Some(Shelf::Gallery { jid: j, part: p, .. }) if *j == jid && p.name() == part) {
            self.gallery = items;
            self.shelf_cursor = self.shelf_cursor.min(self.gallery.len().saturating_sub(1));
        }
    }

    /// Opens the chat of row `i` at its message.
    pub fn open_shelf_row(&mut self, i: usize, tx: &mut Tx) {
        let (jid, name, id) = match &self.shelf {
            Some(Shelf::Saved) => match self.local.saved.get(i) {
                Some(m) => (m.jid.clone(), m.chat.clone(), m.id.clone()),
                None => return,
            },
            Some(Shelf::Gallery { jid, name, .. }) => match self.gallery.get(i) {
                Some(m) => (jid.clone(), name.clone(), m.id.clone()),
                None => return,
            },
            Some(Shelf::Reminders) => match self.reminders().get(i) {
                Some(r) => (r.jid.clone(), String::new(), r.id.clone().unwrap_or_default()),
                None => return,
            },
            None => return,
        };
        self.shelf_cursor = i;
        let name = self.chat(&jid).map_or(name, |c| c.name.clone());
        self.open_chat(jid, name, false, tx);
        if !id.is_empty() {
            self.jump_to(&id, tx);
        }
    }

    /// Lets go of the kept message under the cursor.
    pub fn unsave_row(&mut self, tx: &mut Tx) {
        if self.shelf == Some(Shelf::Reminders) {
            let all = self.reminders();
            let Some(r) = all.get(self.shelf_cursor) else { return };
            self.local.cancel_reminder(r);
            self.shelf_cursor = self.shelf_cursor.min(all.len().saturating_sub(2));
            self.organised(tx);
            self.notify("Reminder removed", tx);
            return;
        }
        if self.shelf != Some(Shelf::Saved) || self.shelf_cursor >= self.local.saved.len() {
            return;
        }
        self.local.saved.remove(self.shelf_cursor);
        self.shelf_cursor = self.shelf_cursor.min(self.local.saved.len().saturating_sub(1));
        self.organised(tx);
    }

    /// Keeps message `idx` of the open chat to come back to, or lets go of it.
    pub fn toggle_saved(&mut self, idx: usize, tx: &mut Tx) {
        let Some(m) = self.saved_of(idx) else { return };
        let on = self.local.toggle_saved(m);
        self.organised(tx);
        self.notify(if on { "Saved" } else { "Removed from saved" }, tx);
    }

    /// Keeps message `idx` and brings it up again at the time `key` names.
    pub fn remind_msg(&mut self, idx: usize, key: char, tx: &mut Tx) {
        let (Some(m), Some(at)) = (self.saved_of(idx), crate::local::snooze_at(key, chrono::Local::now())) else { return };
        self.local.remind_saved(m, at);
        self.organised(tx);
        self.notify(format!("Reminder {}", fmt::when(at)), tx);
    }

    fn saved_of(&self, idx: usize) -> Option<Saved> {
        let (open, m) = (self.open.as_ref()?, self.messages.get(idx)?);
        (!m.is_event()).then(|| Saved { jid: open.jid.clone(), id: m.id.clone(), chat: open.name.clone(), line: m.line(), ts: m.ts, remind: None })
    }
}

/// When a reminder goes, as short as a chat row allows: "19:00", "Fri 08:00", "24/12".
pub fn short_when(at: i64, now: i64) -> String {
    use chrono::TimeZone;
    let (Some(t), Some(n)) = (chrono::Local.timestamp_opt(at, 0).single(), chrono::Local.timestamp_opt(now, 0).single()) else { return String::new() };
    match (t.date_naive() - n.date_naive()).num_days() {
        0 => t.format("%H:%M").to_string(),
        1..=6 => t.format("%a %H:%M").to_string(),
        _ => t.format("%d/%m").to_string(),
    }
}

/// The row at the top of the chat list that opens the reminders, while there are any. Its badge
/// counts them, and turns to the accent once one is due.
pub fn reminders_row(s: &State, p: &Pal) -> El {
    let all = s.reminders();
    if all.is_empty() || s.archived_view || s.sched_view {
        return el();
    }
    let due = all.iter().filter(|r| r.due).count();
    let badge = if due > 0 {
        el().min_w(20.0).h(20.0).px(6.0).radius(10.0).fill(p.accent).center().child(text(due.to_string()).font(ty::BADGE).color(p.on_accent))
    } else {
        text(all.len().to_string()).font(ty::META).color(p.accent)
    };
    row().key("reminders").role("button").label("Reminders").help(if s.style.is_simple() { "" } else { "Space Z" }).w_full().h(44.0).px(14.0).gap(14.0).center_y().radius(10.0)
        .hover_fill(p.hover)
        .child(icons::bell(p.accent))
        .child(text("Reminders").font(ty::NAME).color(p.text).grow(1.0))
        .child(badge)
        .on_press(|s: &mut State| s.toggle_reminders_view())
}

/// The row at the top of the chat list that opens the kept messages, while there are any.
pub fn saved_row(s: &State, p: &Pal) -> El {
    let n = s.local.saved.len();
    if n == 0 || s.archived_view || s.sched_view {
        return el();
    }
    row().key("saved").role("button").label("Saved").help(if s.style.is_simple() { "" } else { "Space B" }).w_full().h(44.0).px(14.0).gap(14.0).center_y().radius(10.0)
        .hover_fill(p.hover)
        .child(icons::bookmark(p.accent))
        .child(text("Saved").font(ty::NAME).color(p.text).grow(1.0))
        .child(text(n.to_string()).font(ty::META).color(p.accent))
        .on_press(|s: &mut State| s.toggle_saved_view())
}

fn back(label: &str, icon: El, p: &Pal) -> El {
    row().key("shelf-back").role("button").label("Back to chats").w_full().h(44.0).px(14.0).gap(14.0).center_y().radius(10.0)
        .hover_fill(p.hover)
        .child(icon)
        .child(text(format!("← {label}")).font(ty::NAME).color(p.text).truncate().grow(1.0).shrink())
        .on_press(|s: &mut State| s.close_shelf())
}

fn item(key: String, i: usize, cursor: bool, lead: El, title: String, line: String, stamp: String, tail: El, s: &State, p: &Pal) -> El {
    let shown = cursor || s.revealed(&key);
    let line = text(line.replace('\n', " ")).font(ty::PREVIEW).color(p.muted).truncate().grow(1.0).shrink();
    let hover = key.clone();
    let mut r = row().key(key).role("option").label(title.clone()).w_full().h(58.0).px(10.0).gap(12.0).center_y().radius(12.0)
        .fill(if cursor { p.hover } else { Color::TRANSPARENT })
        .hover_fill(p.hover)
        .child(lead)
        .child(col().grow(1.0).shrink().gap(3.0)
            .child(row().w_full().gap(8.0).center_y()
                .child(text(title).font(ty::NAME).color(p.text).truncate().grow(1.0).shrink())
                .child(text(stamp).font(ty::META).color(p.faint).nowrap()))
            .child(row().w_full().gap(6.0).center_y().child(if shown { line } else { line.blur(5.0) }).child(tail)))
        .on_hover_change(move |s: &mut State, on, _: &mut Tx| crate::ui::peek(s, &hover, on))
        .on_press(move |s: &mut State, tx: &mut Tx| s.open_shelf_row(i, tx));
    if cursor {
        r = r.border(1.5, p.accent.alpha(0.55));
    }
    r
}

/// The list the sidebar shows in place of the chats.
pub fn list(s: &State, shelf: &Shelf, p: &Pal) -> El {
    let mut rows = col().key("shelf-list").role("listbox").w_full().px(8.0).pb(8.0).gap(2.0);
    let note = |t: &str| row().w_full().justify_center().py(18.0).child(text(t.to_owned()).font(ty::PREVIEW).color(p.faint));
    match shelf {
        Shelf::Saved => {
            rows = rows.child(back("Back to chats", icons::bookmark(p.accent), p));
            for (i, m) in s.local.saved.iter().enumerate() {
                let cursor = s.pane == Pane::List && i == s.shelf_cursor;
                let name = format::name(s.chat(&m.jid).map_or(&m.chat, |c| &c.name), s.sensor);
                let lead = avatar_pic(chat_pic(s, &m.jid).filter(|_| cursor || !s.sensor), &m.jid, &name, 40.0, p.dark);
                let tail = match m.remind {
                    Some(at) => row().gap(4.0).center_y().child(icons::clock(p.accent).size(13.0, 13.0)).child(text(fmt::when(at)).font(ty::META).color(p.accent).nowrap()),
                    None => el(),
                };
                rows = rows.child(item(format!("saved/{}/{}", m.jid, m.id), i, cursor, lead, name, m.line.clone(), fmt::stamp(m.ts), tail, s, p));
            }
            if s.local.saved.is_empty() {
                rows = rows.child(note("Nothing saved"));
            }
        }
        Shelf::Reminders => {
            rows = rows.child(back("Back to chats", icons::bell(p.accent), p));
            let now = crate::organize::now();
            for (i, r) in s.reminders().iter().cloned().collect::<Vec<_>>().into_iter().enumerate() {
                let cursor = s.pane == Pane::List && i == s.shelf_cursor;
                let chat = s.chat(&r.jid);
                let name = format::name(chat.map_or(r.jid.as_str(), |c| c.name.as_str()), s.sensor);
                let lead = avatar_pic(chat_pic(s, &r.jid).filter(|_| cursor || !s.sensor), &r.jid, &name, 40.0, p.dark);
                let line = match (&r.id, chat) {
                    (Some(_), _) => r.line.clone(),
                    (None, Some(c)) => c.last_text.clone(),
                    (None, None) => String::new(),
                };
                let tail = reminder_badge(r.due, r.at, now, 0.0, p);
                let key = format!("remind/{}/{}", r.jid, r.id.as_deref().unwrap_or(""));
                rows = rows.child(item(key, i, cursor, lead, name, line, String::new(), tail, s, p));
            }
            if s.shelf_len() == 0 {
                rows = rows.child(note("No reminders"));
            }
        }
        Shelf::Gallery { name, part, .. } => {
            rows = rows.child(back(&format::name(name, s.sensor), icons::camera(p.accent).size(18.0, 18.0), p));
            let mut chips = row().key("gallery-parts").role("tablist").w_full().px(6.0).pb(8.0).gap(6.0).center_y();
            for g in Part::ALL {
                let on = g == *part;
                let chip = row().key(format!("part/{}", g.name())).role("tab").label(g.label()).h(26.0).px(10.0).center_y().radius(13.0)
                    .fill(if on { p.selected } else { p.field })
                    .child(text(g.label()).font(ty::SMALL).color(if on { p.accent } else { p.muted }).nowrap());
                chips = chips.child(if on { chip } else { chip.hover_fill(p.hover) }.on_press(move |s: &mut State| s.gallery_part(g)));
            }
            rows = rows.child(chips);
            for (i, m) in s.gallery.iter().enumerate() {
                let cursor = s.pane == Pane::List && i == s.shelf_cursor;
                let ink = p.muted;
                let mark = match m.kind.as_str() {
                    "image" => icons::camera(ink).size(18.0, 18.0),
                    "video" => icons::video(ink).size(18.0, 18.0),
                    "document" => icons::doc(ink).size(18.0, 18.0),
                    _ => icons::link(ink),
                };
                let lead = el().size(40.0, 40.0).radius(10.0).center().fill(p.field).child(mark);
                let who = if m.from_me { "You".to_owned() } else if m.sender_name.is_empty() { format::name(name, s.sensor) } else { format::name(&m.sender_name, s.sensor) };
                rows = rows.child(item(format!("gallery/{}", m.id), i, cursor, lead, gallery_line(m, *part), who, fmt::stamp(m.ts), el(), s, p));
            }
            if s.gallery.is_empty() {
                rows = rows.child(note("Nothing here"));
            }
        }
    }
    col().key("shelf-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(12.0).reveal_selected(true).child(rows)
}

/// A reminder's own badge: its time, or filled once it's due.
pub fn reminder_badge(due: bool, at: i64, now: i64, ring: f32, p: &Pal) -> El {
    let (fill, fg, label) = if due { (p.accent, p.on_accent, "Reminder".to_owned()) } else { (p.accent.alpha(0.14), p.accent, short_when(at, now)) };
    // A bell that just came due swings a few times.
    row().h(20.0).px(7.0).gap(4.0).center_y().radius(10.0).fill(fill)
        .child(icons::bell(fg).size(12.0, 12.0).rotate(ring))
        .child(text(label).font(ty::BADGE).color(fg).nowrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gallery_row_names_what_it_holds() {
        let m = |kind: &str, text: &str| Msg { kind: kind.into(), text: text.into(), ..Default::default() };
        assert_eq!(gallery_line(&m("", "cek https://a.id/x ya"), Part::Links), "https://a.id/x");
        assert_eq!(gallery_line(&m("image", ""), Part::Media), "Photo");
        assert_eq!(gallery_line(&m("video", ""), Part::Media), "Video");
        assert_eq!(gallery_line(&m("document", "a.pdf"), Part::Docs), "a.pdf");
        assert_eq!(Part::Links.step(1), Part::Media);
    }
}
