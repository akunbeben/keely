//! Keys in both styles. The Simple style acts on what `simple` decides. Vim's Normal mode moves around the chat list and the open chat; Insert mode types
//! into the search field or the composer. Every key passes through `capture` first.

use rune::{Key, KeyEvent, Tx};

use crate::actions::ChatAct;
use crate::simple::{self, Act, Back, Field};
use crate::{Conn, Dialog, Mode, Pane, State};

/// What the help sheet lists, grouped, as (keys, what it does).
pub const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("Normal", &[
        ("j  k", "Down / up"),
        ("gg  G", "Top / bottom"),
        ("Ctrl-d  Ctrl-u", "Half page"),
        ("h  l", "List / chat"),
        ("Esc", "Back"),
        ("Enter  o", "Open"),
        ("J  K", "Next / previous chat"),
        ("n", "Next unread"),
        ("i  a", "Type"),
        ("/", "Search"),
        ("?", "Help"),
    ]),
    ("Actions", &[
        ("r  e  f", "Reply / edit / forward"),
        ("Space r", "Go to the quoted message"),
        ("dd", "Delete"),
        ("p  u  s", "Pin / mark unread / archive"),
        ("Space a", "Archived chats"),
        ("yy  Space x", "Copy / open link"),
        ("Space f", "Send files"),
        ("Space t  Space T", "Schedule / scheduled list"),
        ("Space s", "Sensor"),
        ("Space c", "Themes"),
        ("c", "New chat"),
    ]),
    ("Insert", &[
        ("Esc  Ctrl-[", "Normal"),
        ("Enter", "Send"),
        ("⇧Enter", "New line"),
        ("Ctrl-n  Ctrl-p", "Search results"),
        ("@", "Mention"),
    ]),
    ("Photo", &[
        ("h  l", "Previous / next"),
        ("q  Esc", "Close"),
    ]),
];

/// What the help sheet lists in the Simple style.
pub const SIMPLE_SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("Chat", &[
        ("Enter", "Send"),
        ("⇧Enter", "New line"),
        ("@", "Mention"),
        ("Esc", "Cancel / close"),
    ]),
    ("List", &[
        ("↑  ↓", "Up / down"),
        ("Enter", "Open"),
    ]),
    ("Photo", &[
        ("←  →", "Previous / next"),
        ("Esc", "Close"),
    ]),
];

/// The leader key, which starts app commands.
pub const LEADER: char = ' ';

/// The letter of a Ctrl chord (`Ctrl-d` gives `'d'`), however the platform spells it.
fn ctrl_char(ev: &KeyEvent) -> Option<char> {
    if !ev.mods.ctrl {
        return None;
    }
    let c = match &ev.key {
        Key::Command(c) => *c,
        Key::Text(t) => t.chars().next()?,
        _ => return None,
    };
    // Some layouts deliver the control character itself (Ctrl-D is U+0004).
    Some(if (c as u32) < 0x20 { char::from(c as u8 + 0x60) } else { c.to_ascii_lowercase() })
}

/// A plain typed character with no Ctrl, Cmd or Alt held.
fn plain_char(ev: &KeyEvent) -> Option<char> {
    if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt {
        return None;
    }
    match &ev.key {
        Key::Text(t) => {
            let mut it = t.chars();
            let c = it.next()?;
            it.next().is_none().then_some(c)
        }
        _ => None,
    }
}

fn is_escape(ev: &KeyEvent) -> bool {
    matches!(ev.key, Key::Escape) || ctrl_char(ev) == Some('[')
}

pub fn capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.linked {
        if matches!(s.conn, Conn::QrExpired) && matches!(ev.key, Key::Enter) {
            s.relink();
            return true;
        }
        return false;
    }
    if s.style.is_simple() {
        return simple(s, ev, tx);
    }
    if s.viewer.is_some() {
        return viewer(s, ev, tx);
    }
    if s.dialog.is_some() {
        return dialog(s, ev, tx);
    }
    if tx.text_focused() {
        return insert(s, ev, tx);
    }
    normal(s, ev, tx)
}

/// The Simple style: carries out what `simple::decide` says.
fn simple(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.viewer.is_some() {
        match ev.key {
            Key::Escape => {
                s.viewer = None;
                s.rest(Pane::Chat, tx);
            }
            Key::Left => s.step_photo(-1),
            Key::Right => s.step_photo(1),
            _ => return false,
        }
        return true;
    }
    if s.dialog.is_some() {
        return false;
    }
    let field = match tx.focused() {
        Some("search") => Some(Field::Search),
        Some("composer") => Some(Field::Composer),
        Some("when") => Some(Field::When),
        Some("theme-search") => Some(Field::Themes),
        _ => None,
    };
    if field == Some(Field::Composer) && tag_picker(s, ev) {
        return true;
    }
    let ctx = simple::Ctx {
        field,
        control: field.is_none() && tx.focused().is_some(),
        in_chat: s.pane == Pane::Chat,
        chat_open: s.open.is_some(),
        forwarding: s.picking.is_some(),
        searching: !s.search.text.is_empty(),
        composing: s.scheduling || !s.attachments.is_empty() || s.editing.is_some() || s.forward.is_some() || s.reply.is_some(),
        in_view: s.sched_view || s.archived_view || s.themes.open,
    };
    match simple::decide(&ctx, ev) {
        Act::Pass => return false,
        Act::Type(Field::Search, text) => {
            s.insert_search(tx);
            s.search.insert(&text);
            s.cursor = 0;
        }
        Act::Type(_, text) => {
            s.insert_composer(tx);
            s.draft.insert(&text);
            s.mention_off = false;
        }
        Act::Move(n) => motion(s, n, tx),
        Act::Open => activate(s, tx),
        Act::Back(b) => go_back(s, b, tx),
    }
    true
}

fn go_back(s: &mut State, b: Back, tx: &mut Tx) {
    match b {
        Back::Schedule => {
            s.close_schedule();
            s.insert_composer(tx);
        }
        Back::Forward => {
            s.cancel_pick();
            s.rest(Pane::Chat, tx);
        }
        Back::ClearSearch => {
            s.search.clear();
            s.cursor = 0;
        }
        Back::LeaveSearch => s.rest(Pane::Chat, tx),
        Back::Compose => {
            s.cancel_compose();
        }
        Back::View if s.themes.open => s.themes_back(tx),
        Back::View if s.sched_view => s.toggle_sched_view(),
        Back::View => s.toggle_archived_view(),
        Back::Chat => s.close_chat(tx),
        Back::Nothing => {}
    }
}

/// Keys in a sheet. Fields type freely; Escape closes any sheet through its `on_escape`.
fn dialog(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let c = plain_char(ev);
    let close = matches!(c, Some('q' | 'n')) || ctrl_char(ev) == Some('[');
    match &s.dialog {
        Some(Dialog::Help) if close || c == Some('?') => s.close_dialog(tx),
        Some(Dialog::Confirm(_)) if close => s.close_dialog(tx),
        Some(Dialog::Confirm(_)) if c == Some('y') || matches!(ev.key, Key::Enter) => s.confirm(tx),
        Some(Dialog::DeleteMsg { .. }) if close => s.close_dialog(tx),
        Some(Dialog::DeleteMsg { idx, .. }) if c == Some('m') => {
            let idx = *idx;
            s.delete_msg(idx, false, tx);
        }
        Some(Dialog::DeleteMsg { idx, everyone: true }) if c == Some('s') => {
            let idx = *idx;
            s.delete_msg(idx, true, tx);
        }
        _ => return false,
    }
    true
}

fn viewer(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let yank = std::mem::take(&mut s.pending) == "y";
    match (plain_char(ev), &ev.key) {
        (Some('y'), _) if yank => {
            if let Some(i) = s.viewer.as_ref().map(|v| v.idx) {
                s.copy_photo(i, tx);
            }
        }
        (Some('y'), _) => s.pending = "y".into(),
        (Some('q'), _) | (_, Key::Escape) => s.viewer = None,
        (Some('h' | 'k'), _) | (_, Key::Left) => s.step_photo(-1),
        (Some('l' | 'j'), _) | (_, Key::Right) => s.step_photo(1),
        _ => {}
    }
    true
}

fn insert(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused() == Some("theme-search") {
        return theme_search(s, ev, tx);
    }
    let search = tx.focused() == Some("search");
    if !search && tag_picker(s, ev) {
        return true;
    }
    if is_escape(ev) {
        // Escape in the time field closes the picker.
        if tx.focused() == Some("when") {
            s.close_schedule();
        }
        if search {
            s.cancel_pick();
        }
        s.normal(if search { Pane::List } else { Pane::Chat }, tx);
        return true;
    }
    if !search {
        return false;
    }
    let n = s.visible().len();
    let step = match (ctrl_char(ev), &ev.key) {
        (Some('n' | 'j'), _) | (_, Key::Down) => 1,
        (Some('p' | 'k'), _) | (_, Key::Up) => -1,
        (_, Key::Enter) if n > 0 => {
            s.open_visible(s.cursor.min(n - 1), true, tx);
            return true;
        }
        _ => return false,
    };
    move_list(s, step);
    true
}

/// Keys in the theme search: Escape goes to the list, which the arrows or Ctrl-n/p move through.
fn theme_search(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match (ctrl_char(ev), &ev.key) {
        _ if is_escape(ev) => s.normal(Pane::List, tx),
        (Some('n' | 'j'), _) | (_, Key::Down) => motion(s, 1, tx),
        (Some('p' | 'k'), _) | (_, Key::Up) => motion(s, -1, tx),
        _ => return false,
    }
    true
}

/// Keys while the "@" tag picker is open: arrows or Ctrl-n/p move, Enter or Tab tags, Escape closes.
fn tag_picker(s: &mut State, ev: &KeyEvent) -> bool {
    let n = s.mention_matches().len();
    if n == 0 {
        return false;
    }
    let step = match (ctrl_char(ev), &ev.key) {
        (Some('n' | 'j'), _) | (_, Key::Down) => 1,
        (Some('p' | 'k'), _) | (_, Key::Up) => -1,
        (_, Key::Enter | Key::Tab) => return s.pick_mention(),
        (_, Key::Escape) => {
            s.mention_off = true;
            return true;
        }
        _ => return false,
    };
    s.mention_cursor = (s.mention_cursor as isize + step).clamp(0, n as isize - 1) as usize;
    true
}

fn move_list(s: &mut State, delta: isize) {
    if s.themes.open {
        let last = s.themes.len().saturating_sub(1) as isize;
        s.themes.cursor = (s.themes.cursor as isize + delta).clamp(0, last) as usize;
        return;
    }
    if s.sched_view {
        let n = s.scheduled.len() as isize;
        if n > 0 {
            s.sched_cursor = (s.sched_cursor as isize + delta).clamp(0, n - 1) as usize;
        }
        return;
    }
    let n = s.visible().len();
    if n == 0 {
        return;
    }
    s.cursor = (s.cursor as isize + delta).clamp(0, n as isize - 1) as usize;
}

fn move_msg(s: &mut State, delta: isize) {
    let n = s.messages.len();
    if n == 0 {
        return;
    }
    let cur = s.msel.unwrap_or(n - 1) as isize;
    let i = (cur + delta).clamp(0, n as isize - 1) as usize;
    s.msel = Some(i);
}

/// Moves the cursor of the active pane.
fn step(s: &mut State, delta: isize) {
    match s.pane {
        Pane::Chat if s.open.is_none() => {
            s.overview_move(delta);
        }
        Pane::List => move_list(s, delta),
        Pane::Chat => move_msg(s, delta),
    }
}

/// Moves the cursor, then scrolls the pane fully to its end when the cursor lands on the first
/// or last item: revealing the row alone leaves the list's padding and edge fade cut off.
fn motion(s: &mut State, delta: isize, tx: &mut Tx) {
    step(s, delta);
    let (pos, len, key) = match s.pane {
        Pane::List if s.themes.open => (s.themes.cursor, s.themes.len(), "theme-scroll"),
        Pane::List if s.sched_view => (s.sched_cursor, s.scheduled.len(), "sched-scroll"),
        Pane::List => (s.cursor, s.visible().len(), "chat-scroll"),
        Pane::Chat if s.open.is_none() => {
            let (pos, len) = s.overview_move(0);
            (pos, len, "welcome-scroll")
        }
        Pane::Chat => (s.msel.unwrap_or(0), s.messages.len(), "messages"),
    };
    if len == 0 {
        return;
    }
    if pos == len - 1 {
        tx.scroll_to_bottom_instant(key);
    } else if pos == 0 {
        tx.scroll_to_y(key, 0.0);
    }
}

fn normal(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.mode = Mode::Normal;
    if is_escape(ev) && s.cancel_pick() {
        return true;
    }
    if is_escape(ev) {
        // Escape steps back: an open chat or the overview to the list, then the list's own views.
        if s.pane == Pane::Chat && s.pending.is_empty() && (s.open.is_none() || !s.cancel_compose()) {
            s.pane = Pane::List;
        } else if s.pending.is_empty() && s.pane == Pane::List && !s.cancel_compose() {
            if s.themes.open {
                s.themes_back(tx);
            } else if s.sched_view {
                s.toggle_sched_view();
            } else if s.archived_view {
                s.toggle_archived_view();
            } else if s.open.is_none() {
                // Escape switches between the chat list and the overview.
                s.pane = Pane::Chat;
            } else {
                s.close_chat(tx);
            }
        }
        s.pending.clear();
        return true;
    }
    let count = s.pending.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<isize>().ok();
    let n = count.unwrap_or(1);
    let half = 8 * n;
    if let Some(c) = ctrl_char(ev) {
        s.pending.clear();
        match c {
            'd' => motion(s, half, tx),
            'u' => motion(s, -half, tx),
            'f' => motion(s, 2 * half, tx),
            'b' => motion(s, -2 * half, tx),
            'n' => motion(s, n, tx),
            'p' => motion(s, -n, tx),
            _ => return false,
        }
        return true;
    }
    match &ev.key {
        Key::Enter => {
            s.pending.clear();
            activate(s, tx);
            return true;
        }
        Key::Down | Key::Up | Key::PageDown | Key::PageUp => {
            let d = match ev.key {
                Key::Down => n,
                Key::Up => -n,
                Key::PageDown => 2 * half,
                _ => -2 * half,
            };
            s.pending.clear();
            motion(s, d, tx);
            return true;
        }
        _ => {}
    }
    let Some(c) = plain_char(ev) else { return false };
    if c.is_ascii_digit() && (c != '0' || !s.pending.is_empty()) && s.pending.chars().all(|p| p.is_ascii_digit()) {
        s.pending.push(c);
        return true;
    }
    let op = s.pending.chars().last().filter(|p| !p.is_ascii_digit());
    s.pending.clear();
    let chat_pane = s.pane == Pane::Chat;
    let sel = s.msel.filter(|_| chat_pane);
    // The theme list: Enter, o or l use a theme, x or dd remove it, / searches.
    if s.themes.open && !chat_pane {
        let i = s.themes.cursor;
        let mut mine = true;
        match (op, c) {
            (None, 'o' | 'l') => s.themes_pick(i, tx),
            (None, 'x') | (Some('d'), 'd') => s.themes_remove(i, tx),
            (None, '/' | 'i' | 'a') => tx.focus("theme-search", false),
            // These act on the chat under the cursor, which is hidden.
            (None, 'p' | 'u' | 's') => {}
            _ => mine = false,
        }
        if mine {
            return true;
        }
    }
    // The scheduled list in the sidebar: e edit, s send now, x or dd delete.
    if s.sched_view && !chat_pane && op.is_none_or(|o| o == 'd')
        && let Some(id) = s.scheduled.get(s.sched_cursor).map(|m| m.id.clone())
    {
        let handled = match (op, c) {
            (None, 'e') => Some(s.sched_edit(&id, tx)),
            (None, 's') => Some(s.sched_send_now(&id, tx)),
            (None, 'x') | (Some('d'), 'd') => Some(s.sched_cancel(&id, tx)),
            (None, 'l') => Some(s.open_sched_chat(tx)),
            _ => None,
        };
        if handled.is_some() {
            return true;
        }
    }
    match (op, c) {
        (Some('g'), 'g') => motion(s, -100_000, tx),
        (Some(LEADER), 'r') => {
            if let Some(i) = sel {
                s.jump_to_quote(i, tx);
            }
        }
        (Some('y'), 'y') => s.yank(tx),
        // Space is the leader: Space then a key runs an app command, as <leader> does in Neovim.
        (Some(LEADER), 'x') => s.open_selected_link(tx),
        (Some(LEADER), 's') => s.toggle_sensor(tx),
        (Some(LEADER), 'c') => s.toggle_themes(tx),
        (Some(LEADER), 'f') => s.pick_files(tx),
        (Some(LEADER), 't') => s.ask_schedule(tx),
        (Some(LEADER), 'T') => s.toggle_sched_view(),
        (Some(LEADER), 'a') => {
            s.toggle_archived_view();
            s.pane = Pane::List;
        }
        (Some('d'), 'd') => match sel {
            Some(i) => s.ask_delete_msg(i, tx),
            None => {
                if let Some((jid, name)) = s.cursor_chat() {
                    if crate::ui::is_group(&jid) {
                        s.notify("Leave the group on your phone before deleting it", tx);
                    } else {
                        s.ask_chat(ChatAct::Delete, jid, name, tx);
                    }
                }
            }
        },
        (Some(LEADER), _) => {}
        (_, 'g' | 'y' | 'd' | LEADER) => s.pending = format!("{}{c}", count.map(|n| n.to_string()).unwrap_or_default()),
        (_, 'r') if sel.is_some() => s.start_reply(sel.unwrap_or_default(), tx),
        (_, 'e') if sel.is_some() => s.start_edit(sel.unwrap_or_default(), tx),
        (_, 'f') if sel.is_some() => s.start_forward(sel.unwrap_or_default(), tx),
        (_, 'p' | 'u' | 's') if !chat_pane => {
            if let Some((jid, _)) = s.cursor_chat() {
                match c {
                    'p' => s.toggle_pin(&jid),
                    'u' => s.toggle_read(&jid),
                    _ => s.toggle_archive(&jid, tx),
                }
            }
        }
        (_, 'G') => match count {
            Some(k) => {
                step(s, -100_000);
                motion(s, k - 1, tx);
            }
            None => motion(s, 100_000, tx),
        },
        (_, 'j') => motion(s, n, tx),
        (_, 'k') => motion(s, -n, tx),
        (_, 'h') => {
            s.pane = Pane::List;
            s.pending.clear();
        }
        (_, 'l') => match s.pane {
            Pane::Chat if s.open.is_none() => s.overview_open(tx),
            Pane::List => {
                let i = s.cursor;
                s.open_visible(i, false, tx);
            }
            Pane::Chat => {}
        },
        (_, 'o') => activate(s, tx),
        (_, 'i' | 'a' | 'A' | 'I') => s.insert_composer(tx),
        (_, 'J') => s.step_chat(n, tx),
        (_, 'K') => s.step_chat(-n, tx),
        (_, 'n') => s.next_unread(tx),
        (_, '/') => s.insert_search(tx),
        (_, 'c') => s.show_dialog(Dialog::NewChat, tx),
        (_, '?') => s.show_dialog(Dialog::Help, tx),
        _ => return false,
    }
    true
}

/// Enter and `o`: open the chat under the cursor to type, or the photo under it.
fn activate(s: &mut State, tx: &mut Tx) {
    match s.pane {
        Pane::List if s.themes.open => s.themes_pick(s.themes.cursor, tx),
        Pane::List if s.sched_view => s.open_sched_chat(tx),
        Pane::List => {
            let i = s.cursor;
            s.open_visible(i, true, tx);
        }
        Pane::Chat if s.open.is_none() => s.overview_open(tx),
        Pane::Chat => match s.msel {
            Some(i) if s.messages.get(i).is_some_and(|m| m.is_media()) => s.view_photo(i),
            Some(i) if s.messages.get(i).is_some_and(|m| m.is_file()) => s.view_file(i, tx),
            _ => s.insert_composer(tx),
        },
    }
}
