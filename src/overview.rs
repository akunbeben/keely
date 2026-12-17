//! What shows with no chat open: a greeting and what needs attention. Escape switches between
//! it and the chat list; j/k move, Enter or `l` opens.

use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};

use crate::bridge::{Chat, Scheduled};
use crate::theme::{Pal, ty};
use crate::ui::{BAR, avatar_pic, chat_pic, peek, preview};
use crate::{Pane, State, fmt, format, icons};

/// Rows each section shows.
const UNREAD_ROWS: usize = 5;
const WAITING_ROWS: usize = 5;
const SCHED_ROWS: usize = 3;

/// The overview's sections as places in the chat list.
pub struct Lists {
    unread: Vec<usize>,
    waiting: Vec<usize>,
    unanswered: Vec<usize>,
}

/// The overview's sections, as both the view and the keys read them.
pub struct Overview<'a> {
    /// Unread chats, newest first.
    unread: Vec<&'a Chat>,
    /// Chats someone wrote last in and waits for an answer, newest first.
    waiting: Vec<&'a Chat>,
    /// Chats where the user asked something a day ago or more and has had no answer.
    unanswered: Vec<&'a Chat>,
    sched: &'a [Scheduled],
}

impl Overview<'_> {
    /// The chat each row opens, top to bottom.
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        let chats = self.unread.iter().take(UNREAD_ROWS).chain(self.waiting.iter().take(WAITING_ROWS)).chain(self.unanswered.iter().take(WAITING_ROWS)).map(|c| c.jid.as_str());
        chats.chain(self.sched.iter().take(SCHED_ROWS).map(|m| m.jid.as_str()))
    }

    fn len(&self) -> usize {
        self.unread.len().min(UNREAD_ROWS) + self.waiting.len().min(WAITING_ROWS) + self.unanswered.len().min(WAITING_ROWS) + self.sched.len().min(SCHED_ROWS)
    }
}

impl State {
    pub fn overview(&self) -> Overview<'_> {
        let lists = self.overview_lists();
        let pick = |v: &[usize]| v.iter().filter_map(|&i| self.chats.get(i)).collect();
        Overview { unread: pick(&lists.unread), waiting: pick(&lists.waiting), unanswered: pick(&lists.unanswered), sched: &self.scheduled }
    }

    /// The overview's sections as places in `chats`, sorted once per change or minute.
    fn overview_lists(&self) -> std::rc::Rc<Lists> {
        let now = crate::organize::now();
        // Who waits and what went unanswered turn with the clock, a minute at a time is enough.
        let key = (self.chats_rev, self.local_rev, now / 60, self.chats.len());
        if let Some((k, v)) = &*self.caches.overview.borrow()
            && *k == key
        {
            return v.clone();
        }
        let mut chats: Vec<usize> = (0..self.chats.len()).filter(|&i| !self.chats[i].archived).collect();
        chats.sort_by_key(|&i| std::cmp::Reverse(self.chats[i].last_ts));
        let (unread, rest): (Vec<usize>, Vec<usize>) = chats.into_iter().partition(|&i| self.chats[i].unread > 0 || self.chats[i].marked_unread);
        let unanswered = rest.iter().copied().filter(|&i| self.local.unanswered(&self.chats[i], now)).collect();
        let waiting = rest.into_iter().filter(|&i| self.local.waiting(&self.chats[i], now)).collect();
        let v = std::rc::Rc::new(Lists { unread, waiting, unanswered });
        *self.caches.overview.borrow_mut() = Some((key, v.clone()));
        v
    }

    /// The keys move through the overview: no chat is open and the right pane has focus.
    pub fn overview_active(&self) -> bool {
        self.open.is_none() && self.pane == Pane::Chat
    }

    /// Moves the overview's cursor by `delta` rows. Returns (row, rows).
    pub fn overview_move(&mut self, delta: isize) -> (usize, usize) {
        let n = self.overview().len();
        self.ov_cursor = (self.ov_cursor as isize + delta).clamp(0, n.saturating_sub(1) as isize) as usize;
        (self.ov_cursor, n)
    }

    /// Opens the chat of the row under the overview's cursor.
    pub fn overview_open(&mut self, tx: &mut Tx) {
        let Some(jid) = self.overview().targets().nth(self.ov_cursor).map(str::to_owned) else { return };
        let name = self.chat(&jid).map(|c| c.name.clone()).unwrap_or_default();
        self.open_chat(jid, name, false, tx);
    }
}

pub fn view(s: &State, p: &Pal) -> El {
    let ov = s.overview();
    let active = s.overview_active();
    let cursor = s.ov_cursor.min(ov.len().saturating_sub(1));
    let mut row_i = 0;
    let mut at_cursor = || {
        row_i += 1;
        active && row_i - 1 == cursor
    };

    let mut body = col().w_full().max_w(560.0).gap(28.0)
        .child(
            row().w_full().gap(16.0).center_y()
                .child(icons::mark(p.accent, p.mark_ink, 52.0))
                .child(col().gap(2.0)
                    .child(text(fmt::greeting()).font(ty::TITLE).color(p.text))
                    .child(text(fmt::today()).font(ty::BODY).color(p.muted))),
        );
    if ov.len() == 0 {
        body = body.child(text("All caught up").font(ty::BODY).color(p.muted));
    }
    if !ov.unread.is_empty() {
        let total: u32 = ov.unread.iter().map(|c| c.unread).sum();
        let rows: Vec<El> = ov.unread.iter().take(UNREAD_ROWS).map(|c| {
            let badge = if c.unread == 0 {
                el().size(10.0, 10.0).radius(5.0).fill(p.accent)
            } else {
                el().min_w(20.0).h(20.0).px(6.0).radius(10.0).fill(p.accent).center()
                    .child(text(if c.unread > 99 { "99+".into() } else { c.unread.to_string() }).font(ty::BADGE).color(p.on_accent))
            };
            chat_line(s, c, preview(c, true, s.sensor, p), badge, at_cursor(), p)
        }).collect();
        let chats = crate::fmt::count(ov.unread.len(), "chat", "chats");
        let count = if total > 0 { format!("{chats} · {}", crate::fmt::count(total as usize, "message", "messages")) } else { chats };
        body = body.child(section("Unread", count, p.accent, rows, p));
    }
    if !ov.waiting.is_empty() {
        let rows: Vec<El> = ov.waiting.iter().take(WAITING_ROWS).map(|c| {
            chat_line(s, c, preview(c, false, s.sensor, p), text(fmt::stamp(c.last_ts)).font(ty::META).color(p.faint), at_cursor(), p)
        }).collect();
        let mut sec = section("Needs reply", ov.waiting.len().to_string(), p.muted, rows, p);
        // The section shows the first few; the list's filter shows them all.
        if ov.waiting.len() > WAITING_ROWS {
            sec = sec.child(
                row().key("ov-all-waiting").role("button").label("Show all").h(30.0).px(10.0).center_y().radius(8.0).hover_fill(p.hover)
                    .child(text(format!("Show all {}", ov.waiting.len())).font(ty::SMALL).color(p.accent))
                    .on_press(|s: &mut State| s.set_filter(crate::local::Filter::Reply)),
            );
        }
        body = body.child(sec);
    }
    if !ov.unanswered.is_empty() {
        let rows: Vec<El> = ov.unanswered.iter().take(WAITING_ROWS).map(|c| {
            chat_line(s, c, preview(c, false, s.sensor, p), text(fmt::stamp(c.last_ts)).font(ty::META).color(p.faint), at_cursor(), p)
        }).collect();
        body = body.child(section("No answer yet", ov.unanswered.len().to_string(), p.muted, rows, p));
    }
    if !ov.sched.is_empty() {
        let alert = ov.sched.iter().any(|m| m.needs_check());
        let rows: Vec<El> = ov.sched.iter().take(SCHED_ROWS).map(|m| crate::schedule::overview_row(s, m, at_cursor(), p)).collect();
        body = body.child(section("Scheduled", ov.sched.len().to_string(), if alert { p.danger } else { p.accent }, rows, p));
    }
    col()
        .key("welcome")
        .grow(1.0)
        .shrink()
        .h_full()
        .fill(p.panel)
        .child(el().w_full().h(BAR).window_drag())
        .child(
            col().key("welcome-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(16.0).reveal_selected(true)
                .child(col().w_full().px(32.0).pt(24.0).pb(BAR).center().child(body)),
        )
}

/// A titled group of rows, with a count beside the title.
fn section(title: &str, count: String, tint: Color, rows: Vec<El>, p: &Pal) -> El {
    col().key(format!("ov-section/{title}")).w_full().gap(8.0)
        .child(row().w_full().gap(8.0).center_y().px(4.0)
            .child(text(title.to_owned()).font(ty::H2).color(p.text))
            .child(text(count).font(ty::META).color(tint)))
        .child(col().w_full().gap(2.0).padding(6.0).radius(14.0).fill(p.header).border(1.0, p.line).children(rows))
}

fn chat_line(s: &State, c: &Chat, line2: El, end: El, cursor: bool, p: &Pal) -> El {
    line(s, format!("ov/{}", c.jid), &c.jid, &c.name, line2, end, cursor, p)
}

/// A row: the chat's picture, name, a second line and something on the right. Pressing it
/// opens the chat.
#[allow(clippy::too_many_arguments)]
pub fn line(s: &State, key: String, jid: &str, name: &str, line2: El, end: El, cursor: bool, p: &Pal) -> El {
    let shown = cursor || s.revealed(&key);
    let name = format::name(name, s.sensor);
    let mask = |e: El| if shown { e } else { e.blur(5.0) };
    let open_jid = jid.to_owned();
    let mut r = row().key(key.clone()).role("button").label(name.clone()).focus_selected(cursor)
        .w_full().h(60.0).px(10.0).gap(12.0).center_y().radius(10.0)
        .fill(if cursor { p.hover } else { Color::TRANSPARENT })
        .hover_fill(p.hover)
        .child(mask(avatar_pic(chat_pic(s, jid).filter(|_| shown), jid, &name, 40.0, p.dark)))
        .child(col().grow(1.0).shrink().gap(3.0)
            .child(mask(text(name).font(ty::NAME).color(p.text).truncate()))
            .child(mask(row().w_full().child(line2))))
        .child(end)
        .on_hover_change(move |s: &mut State, on, _: &mut Tx| peek(s, &key, on))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let name = s.chat(&open_jid).map(|c| c.name.clone()).unwrap_or_default();
            s.open_chat(open_jid.clone(), name, false, tx);
        });
    if cursor {
        r = r.border(1.5, p.accent.alpha(0.7));
    }
    r
}
