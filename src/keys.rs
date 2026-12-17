//! Keys in both styles. The Simple style acts on what `simple` decides. Vim's Normal mode moves around the chat list and the open chat; Insert mode types
//! into the search field or the composer. Every key passes through `capture` first.

use rune::{Key, KeyEvent, Tx};

use crate::ask::{self, Answer, Ask, What};
use crate::simple::{self, Act, Back, Field};
use crate::{Conn, Mode, Pane, State};

/// A key with the modifier of the shortcuts that work in both styles and while typing.
#[cfg(target_os = "macos")]
macro_rules! chord {
    ($k:literal) => { concat!("⌘", $k) };
}
#[cfg(not(target_os = "macos"))]
macro_rules! chord {
    ($k:literal) => { concat!("Ctrl+", $k) };
}

/// What the help lists, grouped, as (keys, what it does).
pub const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("Move", &[
        ("j  k", "Down / up (5j moves five)"),
        ("gg  G", "Top / bottom"),
        ("Ctrl-d  Ctrl-u", "Half page"),
        ("Ctrl-f  Ctrl-b", "Page"),
        ("h  l", "List / chat"),
        ("Enter  o", "Open"),
        ("J  K", "Next / previous chat"),
        ("L", "Peek: open without marking read"),
        ("n", "Next unread"),
        ("Space Space", "Previous chat"),
        ("gh", "Overview"),
        ("/", "Search, or a number for a new chat"),
        ("Esc", "Back"),
        ("?", "Help"),
    ]),
    ("Message", &[
        ("i  a", "Type"),
        ("r  e  f", "Reply / edit / forward"),
        ("+ then 1 … 6", "React"),
        ("v", "Pick several (then f, yy, dd)"),
        ("Space b  Space B", "Save message / saved list"),
        ("Space z", "Remind me of this message"),
        ("u", "Take back the message just sent"),
        ("Space r", "Go to the quoted message"),
        ("yy  Space x", "Copy / open link"),
        ("dd", "Delete"),
        ("Space f", "Send files"),
        ("Space t", "Schedule"),
        ("Space d", "Drop reply, edit and files"),
    ]),
    ("Chat list", &[
        ("Tab  ⇧Tab", "Next / previous filter"),
        ("p  u  s", "Pin / mark unread / archive"),
        ("Space m", "Mute / unmute"),
        ("Space h", "Mark as handled"),
        ("Space z", "Remind me later"),
        ("Space Z", "Reminders"),
        ("dd", "Delete chat"),
        ("c", "New chat"),
        ("Space a", "Archived chats"),
        ("Space T", "Scheduled messages"),
        ("Space g", "Media, docs and links (Tab changes part)"),
    ]),
    ("Scheduled list", &[
        ("e", "Edit"),
        ("s", "Send now"),
        ("x  dd", "Delete"),
        ("l", "Open its chat"),
    ]),
    ("Typing", &[
        ("Esc  Ctrl-[", "Normal"),
        ("Enter", "Send"),
        ("⇧Enter", "New line"),
        ("↑", "Edit your last message"),
        ("@", "Mention"),
        ("/word", "Saved reply"),
        ("/+word text", "Save a reply"),
        ("/-word", "Remove a saved reply"),
        ("/watch word", "Ring for a word, even when muted"),
        ("/quiet 22-7", "Quiet hours (/quiet off)"),
        ("/undo off", "Send at once (/undo on)"),
        ("Ctrl-n  Ctrl-p", "Search results"),
    ]),
    ("Photo", &[
        ("h  l", "Previous / next"),
        ("yy", "Copy"),
        ("q  Esc", "Close"),
    ]),
    ("Anywhere", ANYWHERE),
    ("App", &[
        ("Space s", "Sensor"),
        ("Space c", "Themes (x removes one)"),
    ]),
];

/// Shortcuts that work in both styles, also while typing.
const ANYWHERE: &[(&str, &str)] = &[
    (chord!("K"), "Search"),
    (chord!("N"), "New chat"),
    (chord!("U"), "Send files"),
    (chord!("1 … 9"), "Chat 1 to 9"),
    (chord!("[  ]"), "Previous / next chat"),
    (chord!("/"), "Help"),
    (chord!("Z"), "Take back the message just sent"),
    ("Ctrl+Tab", "Previous chat"),
];

/// What the help lists in the Simple style.
pub const SIMPLE_SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("Chat", &[
        ("Enter", "Send"),
        ("⇧Enter", "New line"),
        ("↑", "Edit your last message"),
        ("@", "Mention"),
        ("/word", "Saved reply"),
        ("/+word text", "Save a reply"),
        ("/-word", "Remove a saved reply"),
        ("/watch word", "Ring for a word, even when muted"),
        ("/quiet 22-7", "Quiet hours (/quiet off)"),
        ("/undo off", "Send at once (/undo on)"),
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
    ("Anywhere", ANYWHERE),
];

/// The leader key, which starts app commands.
pub const LEADER: char = ' ';

/// What can follow a key that waits for another, as (key, what it does): the panel that shows
/// while it waits. `list`: the chat list has the keys, not the open chat.
pub fn hints(prefix: char, list: bool, composing: bool, held: bool) -> Vec<(&'static str, &'static str)> {
    match prefix {
        LEADER => {
            let mut v = vec![("Space", "Previous chat"), ("f", "Send files"), ("t", "Schedule"), ("T", "Scheduled messages"), ("a", "Archived chats")];
            if !list {
                v.extend([("r", "Go to quoted message"), ("x", "Open link"), ("b", "Save message")]);
            }
            if composing {
                v.push(("d", "Drop reply, edit and files"));
            }
            if held {
                v.push(("u", "Take back the sent message"));
            }
            v.extend([("B", "Saved messages"), ("Z", "Reminders"), ("g", "Media, docs and links"), ("m", "Mute / unmute"), ("h", "Mark as handled"), ("z", "Remind me…"), ("s", "Sensor"), ("c", "Themes")]);
            v
        }
        'z' => crate::local::SNOOZES.to_vec(),
        'g' => vec![("g", "Top"), ("h", "Overview")],
        'd' => vec![("d", if list { "Delete chat" } else { "Delete message" })],
        'y' => vec![("y", "Copy")],
        _ => Vec::new(),
    }
}

/// The first `true` at or after `from`, else the first one before it: the next of a ring.
pub fn next_after(marked: &[bool], from: usize) -> Option<usize> {
    let from = from.min(marked.len());
    (from..marked.len()).chain(0..from).find(|&i| marked[i])
}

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

/// What a shortcut that works anywhere does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anywhere {
    Search,
    NewChat,
    Files,
    Help,
    /// Chat 1 to 9 of the list.
    Nth(usize),
    /// The chat after (+1) or before (-1) the open one.
    Step(isize),
    Previous,
}

/// Reads a shortcut that works in both styles and while typing. On macOS these take ⌘, which
/// leaves Ctrl to the Vim keys. Elsewhere both are Ctrl, so the Vim style keeps its own.
pub fn anywhere(ev: &KeyEvent, vim: bool) -> Option<Anywhere> {
    if matches!(ev.key, Key::Tab) && ev.mods.ctrl {
        return Some(Anywhere::Previous);
    }
    let mac = cfg!(target_os = "macos");
    if !ev.mods.cmd || ev.mods.alt || (mac && ev.mods.ctrl) || (!mac && vim) {
        return None;
    }
    let Key::Command(c) = ev.key else { return None };
    Some(match c {
        'k' => Anywhere::Search,
        'n' => Anywhere::NewChat,
        'u' => Anywhere::Files,
        '/' => Anywhere::Help,
        '[' => Anywhere::Step(-1),
        ']' => Anywhere::Step(1),
        '1'..='9' => Anywhere::Nth(c as usize - '0' as usize),
        _ => return None,
    })
}

fn run_anywhere(s: &mut State, a: Anywhere, tx: &mut Tx) {
    s.viewer = None;
    match a {
        Anywhere::Search | Anywhere::NewChat => s.insert_search(tx),
        Anywhere::Files => s.pick_files(tx),
        Anywhere::Help => s.toggle_help(tx),
        Anywhere::Nth(n) => s.open_nth(n, tx),
        Anywhere::Step(d) => s.step_chat(d, tx),
        Anywhere::Previous => s.alternate_chat(tx),
    }
}

pub fn capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.linked {
        if matches!(s.conn, Conn::QrExpired) && matches!(ev.key, Key::Enter) {
            s.relink();
            return true;
        }
        return false;
    }
    // While a sent message waits, undo takes it back. Otherwise undo is the field's own.
    if s.held.is_some() && ev.key == Key::Command('z') && ev.mods.cmd && !ev.mods.shift && s.draft.text.is_empty() {
        return s.undo_send(tx);
    }
    if let Some(a) = anywhere(ev, !s.style.is_simple()) {
        run_anywhere(s, a, tx);
        return true;
    }
    if s.help_view {
        return help(s, ev, tx);
    }
    if s.style.is_simple() {
        return simple(s, ev, tx);
    }
    if s.viewer.is_some() {
        return viewer(s, ev, tx);
    }
    if s.ask.is_some() && (!tx.text_focused() || is_escape(ev)) {
        return answer(s, ev, tx);
    }
    if tx.text_focused() {
        return insert(s, ev, tx);
    }
    normal(s, ev, tx)
}

/// Keys over the help sheet: `j` `k` and the arrows scroll it, `q`, `?` or Escape closes it, and
/// logging out takes its own answer. Nothing reaches what's behind.
fn help(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.ask.is_some() && !s.style.is_simple() {
        return answer(s, ev, tx);
    }
    if is_escape(ev) {
        if s.ask.is_some() {
            s.answer(Answer::No, tx);
        } else {
            s.toggle_help(tx);
        }
        return true;
    }
    let rows = match (ctrl_char(ev), plain_char(ev), &ev.key) {
        (Some('d' | 'f'), ..) | (.., Key::PageDown) => 6,
        (Some('u' | 'b'), ..) | (.., Key::PageUp) => -6,
        (_, Some('j'), _) | (.., Key::Down) => 1,
        (_, Some('k'), _) | (.., Key::Up) => -1,
        (_, Some('q' | '?'), _) => {
            s.toggle_help(tx);
            return true;
        }
        // A button with focus takes Enter and Tab; the window keeps its own shortcuts.
        _ => return !matches!(ev.key, Key::Enter | Key::Tab) && !ev.mods.cmd,
    };
    s.help_scroll(rows, tx);
    true
}

/// Keys while a question waits: its own letters answer, Escape says no. Other letters do
/// nothing, so a slip can't delete or send.
fn answer(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is_escape(ev) {
        s.answer(Answer::No, tx);
        return true;
    }
    let Some(c) = plain_char(ev) else { return matches!(ev.key, Key::Enter) };
    if let Some(a) = s.ask.as_ref().and_then(|q| ask::answer(&q.what, c)) {
        s.answer(a, tx);
    }
    true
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
    if s.ask.is_some() && ev.key == Key::Escape {
        s.answer(Answer::No, tx);
        return true;
    }
    let field = match tx.focused() {
        Some("search") => Some(Field::Search),
        Some("composer") => Some(Field::Composer),
        Some("when") => Some(Field::When),
        Some("theme-search") => Some(Field::Themes),
        _ => None,
    };
    if field == Some(Field::Composer) && (tag_picker(s, ev) || snippet_picker(s, ev) || edit_last(s, ev, tx)) {
        return true;
    }
    let ctx = simple::Ctx {
        field,
        control: field.is_none() && tx.focused().is_some(),
        in_chat: s.pane == Pane::Chat,
        chat_open: s.open.is_some(),
        forwarding: s.picking.is_some(),
        searching: !s.search.text.is_empty(),
        composing: s.scheduling || s.editing.is_some() || s.forward.is_some() || s.reply.is_some(),
        in_view: s.sched_view || s.archived_view || s.themes.open || s.shelf.is_some(),
    };
    match simple::decide(&ctx, ev) {
        Act::Pass => return false,
        Act::Type(Field::Search, text) => {
            s.insert_search(tx);
            s.search.insert(&text);
            s.search_changed(tx);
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
        Back::ClearSearch => s.clear_search(),
        Back::LeaveSearch => s.rest(Pane::Chat, tx),
        Back::Compose => {
            // An edit that changed stays: only its own cross drops it.
            if !s.cancel_compose() {
                s.close_chat(tx);
            }
        }
        Back::View if s.shelf.is_some() => s.close_shelf(),
        Back::View if s.themes.open => s.themes_back(tx),
        Back::View if s.sched_view => s.toggle_sched_view(),
        Back::View => s.toggle_archived_view(),
        Back::Chat => s.close_chat(tx),
        Back::Nothing => {}
    }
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
        // The window's own shortcuts, such as closing it, still work over a photo.
        _ if ev.mods.cmd => return false,
        _ => {}
    }
    true
}

/// The Up arrow in an empty composer opens your last message for editing.
fn edit_last(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    matches!(ev.key, Key::Up) && !ev.mods.shift && s.draft.text.is_empty() && !s.composing() && s.edit_last(tx)
}

fn insert(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused() == Some("theme-search") {
        return theme_search(s, ev, tx);
    }
    let search = tx.focused() == Some("search");
    if !search && (tag_picker(s, ev) || snippet_picker(s, ev)) {
        return true;
    }
    if is_escape(ev) {
        // Escape in the time field closes the picker.
        if tx.focused() == Some("when") {
            s.close_schedule();
        }
        if search {
            s.cancel_pick();
            s.clear_search();
        }
        s.normal(if search { Pane::List } else { Pane::Chat }, tx);
        return true;
    }
    if !search {
        return tx.focused() == Some("composer") && edit_last(s, ev, tx);
    }
    let n = s.list_len();
    let step = match (ctrl_char(ev), &ev.key) {
        (Some('n' | 'j'), _) | (_, Key::Down) => 1,
        (Some('p' | 'k'), _) | (_, Key::Up) => -1,
        (_, Key::Enter) if n > 0 => {
            s.open_visible(s.cursor.min(n - 1), true, tx);
            return true;
        }
        (_, Key::Enter) => {
            s.start_new_chat(tx);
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

/// Keys while the saved replies show: arrows or Ctrl-n/p move, Enter or Tab takes one, Escape
/// closes them so "/word" can be sent as it is.
fn snippet_picker(s: &mut State, ev: &KeyEvent) -> bool {
    let n = s.snippet_matches().len();
    if n == 0 {
        return false;
    }
    let step = match (ctrl_char(ev), &ev.key) {
        (Some('n' | 'j'), _) | (_, Key::Down) => 1,
        (Some('p' | 'k'), _) | (_, Key::Up) => -1,
        (_, Key::Enter | Key::Tab) if !ev.mods.shift => return s.pick_snippet(),
        (_, Key::Escape) => {
            s.snippet_off = true;
            return true;
        }
        _ => return false,
    };
    s.mention_cursor = (s.mention_cursor as isize + step).clamp(0, n as isize - 1) as usize;
    true
}

fn move_list(s: &mut State, delta: isize) {
    if s.shelf.is_some() {
        let last = s.shelf_len().saturating_sub(1) as isize;
        s.shelf_cursor = (s.shelf_cursor as isize + delta).clamp(0, last) as usize;
        return;
    }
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
    let n = s.list_len();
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
        Pane::List if s.shelf.is_some() => (s.shelf_cursor, s.shelf_len(), "shelf-scroll"),
        Pane::List if s.themes.open => (s.themes.cursor, s.themes.len(), "theme-scroll"),
        Pane::List if s.sched_view => (s.sched_cursor, s.scheduled.len(), "sched-scroll"),
        Pane::List => (s.cursor, s.list_len(), "chat-scroll"),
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

/// Escape in Normal mode steps back one thing at a time and stops at the chat list. It never
/// closes the open chat or drops files: those have their own keys.
fn escape(s: &mut State, tx: &mut Tx) {
    if s.cancel_pick() || !std::mem::take(&mut s.pending).is_empty() {
        return;
    }
    if s.pane == Pane::Chat && !s.marks.is_empty() {
        s.marks.clear();
        return;
    }
    if s.pane == Pane::List && s.shelf.is_some() {
        s.close_shelf();
        return;
    }
    if s.pane == Pane::Chat {
        if s.open.is_none() || !s.cancel_compose() {
            s.pane = Pane::List;
        }
    } else if s.themes.open {
        s.themes_back(tx);
    } else if s.sched_view {
        s.toggle_sched_view();
    } else if s.archived_view {
        s.toggle_archived_view();
    } else if !s.search.text.is_empty() {
        s.clear_search();
    } else if s.open.is_some() {
        // Its draft and files stay with it for when it opens again.
        s.close_chat(tx);
    }
}

fn normal(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.mode = Mode::Normal;
    if is_escape(ev) {
        escape(s, tx);
        return true;
    }
    let count = s.pending.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<isize>().ok();
    let n = count.unwrap_or(1);
    // Half of what's on screen in a chat; the list's rows are all one height.
    let half = n * if s.pane == Pane::Chat && s.open.is_some() { (s.msg_range.len() as isize / 2).max(3) } else { 8 };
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
        // Tab goes through the list's filters.
        Key::Tab if s.pane == Pane::List && matches!(s.shelf, Some(crate::shelf::Shelf::Gallery { .. })) => {
            s.pending.clear();
            if let Some(crate::shelf::Shelf::Gallery { part, .. }) = &s.shelf {
                let next = part.step(if ev.mods.shift { -1 } else { 1 });
                s.gallery_part(next);
            }
            return true;
        }
        Key::Tab if s.pane == Pane::List && !s.themes.open && s.shelf.is_none() => {
            s.pending.clear();
            let f = s.filter.step(if ev.mods.shift { -1 } else { 1 });
            s.set_filter(f);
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
    // The saved messages or a gallery: Enter, o or l open the message, x or dd let go of a saved one.
    if s.shelf.is_some() && !chat_pane {
        let mut mine = true;
        match (op, c) {
            (None, 'o' | 'l') => s.open_shelf_row(s.shelf_cursor, tx),
            (None, 'x') | (Some('d'), 'd') => s.unsave_row(tx),
            // These act on the chat under the cursor, which is hidden.
            (None, 'p' | 'u' | 's' | 'L') => {}
            _ => mine = false,
        }
        if mine {
            return true;
        }
    }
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
    // The scheduled list in the sidebar: e edit, s send now, x or dd delete. Sending and
    // deleting ask first: `s` archives in the chat list, one view away.
    if s.sched_view && !chat_pane && op.is_none_or(|o| o == 'd')
        && let Some((id, jid)) = s.scheduled.get(s.sched_cursor).map(|m| (m.id.clone(), m.jid.clone()))
    {
        let ask = |what| Ask { what, name: s.chats.iter().find(|c| c.jid == jid).map(|c| c.name.clone()).unwrap_or_default(), jid: jid.clone(), id: id.clone(), in_chat: false, more: Vec::new() };
        let handled = match (op, c) {
            (None, 'e') => Some(s.sched_edit(&id, tx)),
            (None, 's') => Some(s.ask(ask(What::SendNow), tx)),
            (None, 'x') | (Some('d'), 'd') => Some(s.ask(ask(What::DeleteSched), tx)),
            (None, 'l') => Some(s.open_sched_chat(tx)),
            // The chat list's keys for the chat under the cursor, which isn't shown here.
            (None, 'p' | 'u') => Some(()),
            _ => None,
        };
        if handled.is_some() {
            return true;
        }
    }
    normal_keys(s, op, c, count, sel, tx)
}

/// The keys every view shares.
fn normal_keys(s: &mut State, op: Option<char>, c: char, count: Option<isize>, sel: Option<usize>, tx: &mut Tx) -> bool {
    let n = count.unwrap_or(1);
    let chat_pane = s.pane == Pane::Chat;
    match (op, c) {
        (Some('g'), 'g') => motion(s, -100_000, tx),
        (Some('g'), 'h') => {
            s.close_chat(tx);
            s.pane = Pane::Chat;
        }
        (Some(LEADER), 'r') => {
            if let Some(i) = sel {
                s.jump_to_quote(i, tx);
            }
        }
        (Some('y'), 'y') if chat_pane && !s.marks.is_empty() => s.copy_marks(tx),
        (Some('y'), 'y') => s.yank(tx),
        (None, 'v') if sel.is_some() => s.toggle_mark(sel.unwrap_or_default()),
        (None, 'u') if chat_pane => {
            if !s.undo_send(tx) {
                s.notify("Nothing to take back", tx);
            }
        }
        (Some(LEADER), 'u') => {
            s.undo_send(tx);
        }
        (Some(LEADER), 'b') => {
            if let Some(i) = sel {
                s.toggle_saved(i, tx);
            }
        }
        (Some(LEADER), 'B') => s.toggle_saved_view(),
        (Some(LEADER), 'Z') => s.toggle_reminders_view(),
        (Some(LEADER), 'g') => s.open_gallery(tx),
        // Space is the leader: Space then a key runs an app command, as <leader> does in Neovim.
        (Some(LEADER), LEADER) => s.alternate_chat(tx),
        (Some(LEADER), 'x') => s.open_selected_link(tx),
        (Some(LEADER), 's') => s.toggle_sensor(tx),
        (Some(LEADER), 'c') => s.toggle_themes(tx),
        (Some(LEADER), 'f') => s.pick_files(tx),
        (Some(LEADER), 't') => s.ask_schedule(tx),
        (Some(LEADER), 'T') => s.toggle_sched_view(),
        (Some(LEADER), 'm') => {
            if let Some(jid) = s.target_chat() {
                s.toggle_mute(&jid, tx);
            }
        }
        (Some(LEADER), 'h') => {
            if let Some(jid) = s.target_chat() {
                s.mark_handled(&jid, tx);
            }
        }
        (Some(LEADER), 'z') if s.target_chat().is_some() => s.pending = "z".into(),
        // In a chat the reminder is for the message selected; in the list, for the chat.
        (Some('z'), _) => match (sel, s.target_chat()) {
            (Some(i), _) => s.remind_msg(i, c, tx),
            (None, Some(jid)) => s.snooze(&jid, c, tx),
            _ => {}
        },
        (None, '+') if sel.is_some() => s.pending = "+".into(),
        (Some('+'), _) => {
            if let (Some(i), Some((_, emoji))) = (sel, crate::actions::REACTIONS.iter().find(|(k, _)| k.starts_with(c))) {
                s.react(i, emoji, tx);
            }
        }
        (Some(LEADER), 'd') => {
            if s.discard_compose() {
                s.notify("Composer cleared", tx);
            }
        }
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
                        s.ask_chat(What::DeleteChat, jid, name, tx);
                    }
                }
            }
        },
        (Some(LEADER), _) => s.notify(format!("No command on Space {c}"), tx),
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
        (_, 'h') => s.pane = Pane::List,
        (_, 'l') => match s.pane {
            Pane::Chat if s.open.is_none() => s.overview_open(tx),
            Pane::List if s.open.is_some() && s.cursor_chat().is_some_and(|(j, _)| s.is_open(&j)) => s.pane = Pane::Chat,
            Pane::List => {
                let i = s.cursor;
                s.open_visible(i, false, tx);
            }
            Pane::Chat => {}
        },
        // Looks into the chat under the cursor and leaves it unread. In a chat peeked at, it
        // marks it read.
        (_, 'L') => match (s.pane, s.cursor_chat()) {
            (Pane::List, Some((jid, name))) if !s.is_open(&jid) => s.peek_chat(jid, name, tx),
            _ => s.read_peeked(tx),
        },
        (_, 'o') => activate(s, tx),
        (_, 'i' | 'a' | 'A' | 'I') => s.insert_composer(tx),
        (_, 'J') => s.step_chat(n, tx),
        (_, 'K') => s.step_chat(-n, tx),
        (_, 'n') => s.next_unread(tx),
        (_, '/' | 'c') => s.insert_search(tx),
        (_, '?') => s.toggle_help(tx),
        _ => return false,
    }
    true
}

/// Enter and `o`: open the chat under the cursor to type, or the photo under it.
fn activate(s: &mut State, tx: &mut Tx) {
    match s.pane {
        Pane::List if s.shelf.is_some() => s.open_shelf_row(s.shelf_cursor, tx),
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
            Some(i) if s.messages.get(i).is_some_and(|m| m.is_audio()) => s.play_voice(i, tx),
            _ => s.insert_composer(tx),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn the_next_unread_follows_the_open_chat_and_wraps() {
        let marked = [true, false, true, false];
        assert_eq!(next_after(&marked, 1), Some(2));
        assert_eq!(next_after(&marked, 3), Some(0), "past the last one it starts over");
        assert_eq!(next_after(&[false, false], 0), None);
        assert_eq!(next_after(&marked, 9), Some(0));
    }

    #[test]
    fn shortcuts_that_work_anywhere() {
        let cmd = |c: char| KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), ..Mods::NONE } };
        assert_eq!(anywhere(&cmd('k'), false), Some(Anywhere::Search));
        assert_eq!(anywhere(&cmd('3'), false), Some(Anywhere::Nth(3)));
        assert_eq!(anywhere(&cmd('c'), false), None, "copy stays the field's");
        let tab = KeyEvent { key: Key::Tab, mods: Mods { ctrl: true, ..Mods::NONE } };
        assert_eq!(anywhere(&tab, true), Some(Anywhere::Previous));
        // Vim's own Ctrl-d must not be read as a shortcut.
        let ctrl_d = KeyEvent { key: Key::Command('d'), mods: Mods { ctrl: true, cmd: !cfg!(target_os = "macos"), ..Mods::NONE } };
        assert_eq!(anywhere(&ctrl_d, true), None);
    }

    #[test]
    fn the_leader_lists_what_applies() {
        let keys = |list, composing| hints(LEADER, list, composing, false).into_iter().map(|(k, _)| k).collect::<Vec<_>>();
        assert!(!keys(true, false).contains(&"r") && keys(false, false).contains(&"r"));
        assert!(!keys(false, false).contains(&"d") && keys(false, true).contains(&"d"));
    }
}
