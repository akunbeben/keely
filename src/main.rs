//! A keyboard-first WhatsApp client for one-to-one chats, built with Rune.

#![forbid(unsafe_code)]

mod actions;
mod ask;
mod attach;
mod bridge;
#[cfg(target_os = "macos")]
mod call;
mod cache;
mod find;
mod fmt;
mod format;
mod help;
mod icons;
mod keys;
mod linkcard;
mod local;
mod login;
mod menus;
mod motion;
mod notify;
mod organize;
mod overview;
#[cfg(target_os = "macos")]
mod preview;
mod qr;
mod scenes;
mod settings;
mod shelf;
mod simple;
mod composer;
mod schedule;
mod theme;
mod themes;
mod ui;
mod voice;
mod vscode;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bridge::{Bridge, Chat, Command, Event, Hit, Member, Msg, Scheduled};
use rune::{App, AppHandle, AppSpec, Image, ImageCache, TextEdit, Titlebar, Tx};
use simple::Style;

pub enum Conn {
    Starting,
    Qr(qr::Qr),
    QrExpired,
    Connecting,
    Ready,
    Offline,
    /// The bridge process ended.
    Down,
}

/// Vim modes: Normal moves around, Insert types into the focused field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
}

/// The pane Normal-mode motions act on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    List,
    Chat,
}

/// A photo shown full size: the index of its message, and the image at full resolution.
pub struct Viewer {
    pub idx: usize,
    pub image: Option<Image>,
}

pub struct Open {
    pub jid: String,
    pub name: String,
}

pub struct State {
    pub conn: Conn,
    /// Linked at least once this run: keeps the chat screen up while reconnecting.
    pub linked: bool,
    pub chats: Vec<Chat>,
    /// Bumped whenever `chats` is replaced, to key caches of what's derived from it.
    pub chats_rev: u64,
    /// The last `visible()` answer and what it was computed from.
    visible_cache: RefCell<Option<(u64, String, bool, local::Filter, u64, Rc<[usize]>)>>,
    /// Derived lists the view reads many times a frame, each with what it was built from.
    pub(crate) caches: cache::Derived,
    /// Mutes, reminders, handled chats and saved replies: Keely's own, not WhatsApp's.
    pub local: local::Local,
    local_path: Option<std::path::PathBuf>,
    /// Bumped whenever `local` changes or a reminder comes due.
    pub local_rev: u64,
    /// When the next reminder comes due.
    next_due: Option<i64>,
    /// What the chat list shows.
    pub filter: local::Filter,
    /// The number on the app's icon.
    badge: u32,
    /// Escape closed the saved-reply picker until the draft changes.
    pub snippet_off: bool,
    msg_cache: cache::MsgCache,
    pub search: TextEdit,
    /// Highlighted row in the filtered chat list.
    pub cursor: usize,
    /// Vim keys, or the Simple style for people who mostly use the mouse.
    pub style: Style,
    /// Where the choices are saved; `None` in tests and headless renders.
    settings: Option<std::path::PathBuf>,
    pub mode: Mode,
    pub pane: Pane,
    /// Selected message in the chat pane, as an index into `messages`.
    pub msel: Option<usize>,
    /// A count or operator typed in Normal mode, waiting for its motion ("5", "g", "y").
    pub pending: String,
    pub viewer: Option<Viewer>,
    /// A photo `yy` asked for, still decoding: it goes to the clipboard once ready.
    copying: Option<Image>,
    cache: Option<ImageCache>,
    /// Asks for a frame from another thread.
    waker: Option<rune::Waker>,
    /// Messages of the open chat in view, as the list reports them.
    pub msg_range: std::ops::Range<usize>,
    /// When the app started: every motion's clock.
    pub epoch: Instant,
    /// The message flashed, and when.
    pub flash: Option<(String, Instant)>,
    /// When the connection state last changed.
    pub conn_since: Instant,
    /// When a download the user asked for last started.
    pub download_since: Option<Instant>,
    /// When the search text last changed.
    pub search_since: Option<Instant>,
    /// Something moved last frame: one more draws it at rest.
    pub was_moving: bool,
    /// Rows of the chat list in view, as the list reports them.
    pub list_range: std::ops::Range<usize>,
    /// Photos of the open chat already asked of the bridge, by message id.
    fetch_asked: std::collections::HashSet<String>,
    /// Photos of the open chat, by file path.
    pub imgs: HashMap<String, Image>,
    /// Chat pictures, by file path.
    pub avatars: HashMap<String, Image>,
    /// The picture file of each person who writes in a group, by JID.
    pub faces: HashMap<String, String>,
    ready: usize,
    pub open: Option<Open>,
    pub messages: Vec<Msg>,
    /// Chats where someone is typing, with who (in a group) or "", until when it shows unless
    /// renewed: a lost "paused" must not leave it on.
    pub typing: HashMap<String, (String, Instant)>,
    pub draft: TextEdit,
    /// Unsent messages of the chats that aren't open.
    drafts: HashMap<String, composer::Composer>,
    /// A question waiting for a yes, shown in line.
    pub ask: Option<ask::Ask>,
    /// The sidebar shows help instead of the chats, scrolled this far.
    pub help_view: bool,
    pub help_y: f32,
    /// The address book, for starting a chat by name.
    pub contacts: Vec<Member>,
    /// Messages the search found, and the text they were found for.
    pub hits: Vec<Hit>,
    hits_for: String,
    /// When the search asks the archive, once typing pauses.
    search_due: Option<Instant>,
    /// How far back the open chat is loaded.
    pub older: find::Older,
    /// The open chat shows messages from far back and not its newest ones.
    pub detached: bool,
    /// The message to select once the messages around it arrive.
    jump: Option<String>,
    /// The voice message playing or paused.
    voice: Option<voice::Voice>,
    /// Unread messages of the chat just opened, until its history says which they are.
    unread_pending: u32,
    /// The first message that was unread when the chat opened, and how many were: a line above it.
    pub unread_mark: Option<(String, u32)>,
    /// Messages that arrived below what's on screen.
    pub below: u32,
    /// The saved messages or a chat's gallery, shown in the sidebar in place of the chats.
    pub shelf: Option<shelf::Shelf>,
    pub shelf_cursor: usize,
    /// The gallery the sidebar shows.
    pub gallery: Vec<Msg>,
    /// Messages of the open chat picked to forward, copy or delete together, by id.
    pub marks: std::collections::BTreeSet<String>,
    /// A sent text message and when it really goes: until then it can be taken back.
    pub held: Option<(local::Held, Instant)>,
    /// When Enter last sent or was pressed on the empty composer, to tell a double Enter.
    pub last_enter: Option<Instant>,
    /// The open chat is only looked at: its messages stay unread until the user types or says so.
    pub peeking: bool,
    /// The chat open before this one, to switch back to.
    pub last_chat: Option<String>,
    /// Files waiting to be sent with the draft as caption.
    pub attachments: Vec<std::path::PathBuf>,
    /// Their pictures, by file path.
    thumbs: HashMap<std::path::PathBuf, attach::Thumb>,
    /// Videos and documents downloading because the user asked to open them.
    pub downloading: std::collections::HashSet<String>,
    /// The message the draft replies to.
    pub reply: Option<String>,
    /// The message the draft forwards.
    pub forward: Option<composer::Forward>,
    /// A message to forward, until a chat is opened for it.
    pub picking: Option<composer::Forward>,
    /// The message the draft edits.
    pub editing: Option<String>,
    /// The preview of the draft's link.
    pub link: Option<linkcard::LinkCard>,
    /// The link whose preview was closed, while the draft keeps it.
    pub link_off: Option<String>,
    /// The list shows archived chats instead of the others.
    pub archived_view: bool,
    /// Sensor mode, for sharing the screen: names stay, numbers are masked, and message text,
    /// previews, photos and profile photos are hidden except where the pointer or the cursor is.
    pub sensor: bool,
    /// The message or chat the pointer is over, shown unblurred in sensor mode.
    pub peek: Option<String>,
    /// Members of the groups opened this run, for tagging.
    pub members: HashMap<String, Vec<Member>>,
    /// People tagged in the draft.
    tagged: Vec<Member>,
    /// Highlighted row of the tag picker.
    pub mention_cursor: usize,
    /// Escape closed the tag picker until the draft changes.
    pub mention_off: bool,
    /// Messages waiting to be sent later, from every chat, soonest first.
    pub scheduled: Vec<Scheduled>,
    /// The time picker is open above the composer: Enter schedules the draft instead of sending.
    pub scheduling: bool,
    /// The scheduled message the composer edits, while the picker is open.
    pub sched_edit: Option<schedule::SchedEdit>,
    /// The send time typed in the schedule picker.
    pub when: TextEdit,
    /// The sidebar lists every scheduled message instead of the chats.
    pub sched_view: bool,
    /// VS Code themes, and the sidebar's list of them.
    pub themes: themes::Themes,
    /// Highlighted row of the scheduled list.
    pub sched_cursor: usize,
    /// Highlighted row of the overview shown with no chat open.
    pub ov_cursor: usize,
    /// A number typed in the search is being looked up on WhatsApp.
    pub checking: bool,
    pub toast: Option<(String, Instant)>,
    focused: bool,
    bridge: Option<Bridge>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            conn: Conn::Starting,
            linked: false,
            chats: Vec::new(),
            chats_rev: 0,
            visible_cache: RefCell::new(None),
            caches: cache::Derived::default(),
            local: local::Local::default(),
            local_path: None,
            local_rev: 0,
            next_due: None,
            filter: local::Filter::All,
            badge: 0,
            snippet_off: false,
            msg_cache: cache::MsgCache::new(8),
            search: TextEdit::default(),
            cursor: 0,
            style: Style::default(),
            settings: None,
            mode: Mode::Normal,
            pane: Pane::List,
            msel: None,
            pending: String::new(),
            viewer: None,
            copying: None,
            cache: None,
            waker: None,
            imgs: HashMap::new(),
            fetch_asked: std::collections::HashSet::new(),
            msg_range: 0..0,
            list_range: 0..0,
            epoch: Instant::now(),
            flash: None,
            conn_since: Instant::now(),
            search_since: None,
            download_since: None,
            was_moving: false,
            avatars: HashMap::new(),
            faces: HashMap::new(),
            ready: 0,
            open: None,
            messages: Vec::new(),
            typing: HashMap::new(),
            draft: TextEdit::default(),
            drafts: HashMap::new(),
            ask: None,
            help_view: false,
            help_y: 0.0,
            shelf: None,
            shelf_cursor: 0,
            gallery: Vec::new(),
            marks: std::collections::BTreeSet::new(),
            held: None,
            last_enter: None,
            peeking: false,
            last_chat: None,
            contacts: Vec::new(),
            hits: Vec::new(),
            hits_for: String::new(),
            search_due: None,
            older: find::Older::Idle,
            detached: false,
            jump: None,
            voice: None,
            unread_pending: 0,
            unread_mark: None,
            below: 0,
            reply: None,
            forward: None,
            picking: None,
            attachments: Vec::new(),
            thumbs: HashMap::new(),
            downloading: std::collections::HashSet::new(),
            editing: None,
            link: None,
            link_off: None,
            archived_view: false,
            sensor: false,
            peek: None,
            members: HashMap::new(),
            tagged: Vec::new(),
            mention_cursor: 0,
            mention_off: false,
            scheduled: Vec::new(),
            scheduling: false,
            sched_edit: None,
            when: TextEdit::default(),
            sched_view: false,
            themes: themes::Themes::default(),
            sched_cursor: 0,
            ov_cursor: 0,
            checking: false,
            toast: None,
            focused: true,
            bridge: None,
        }
    }
}

const TOAST_FOR: Duration = Duration::from_secs(4);
/// Chat pictures decoded beyond what's on screen, so scrolling back shows them at once.
const AVATARS_KEPT: usize = 64;
/// Rows of the chat list above and below the view whose pictures are decoded ahead.
const AVATAR_MARGIN: usize = 12;
/// Decoded photos kept before those far from view are let go.
const PHOTOS_KEPT: usize = 24;
/// How long "typing…" stays without a fresh composing event; WhatsApp resends it while typing.
const TYPING_FOR: Duration = Duration::from_secs(15);

impl State {
    pub fn send_cmd(&self, cmd: Command) {
        self.send(cmd);
    }

    fn send(&self, cmd: Command) {
        if let Some(b) = &self.bridge {
            b.send(cmd);
        }
    }

    /// Indices into `chats` that match the search, in list order.
    pub fn visible(&self) -> Rc<[usize]> {
        if let Some((rev, q, archived, filter, local, v)) = &*self.visible_cache.borrow()
            && *rev == self.chats_rev
            && *archived == self.archived_view
            && *filter == self.filter
            && *local == self.local_rev
            && *q == self.search.text
        {
            return v.clone();
        }
        let v: Rc<[usize]> = self.filter_chats().into();
        *self.visible_cache.borrow_mut() = Some((self.chats_rev, self.search.text.clone(), self.archived_view, self.filter, self.local_rev, v.clone()));
        v
    }

    fn filter_chats(&self) -> Vec<usize> {
        let q = self.search.text.trim().to_lowercase();
        let digits: String = q.chars().filter(char::is_ascii_digit).collect();
        let now = organize::now();
        // A search looks through every chat; the filter narrows the list only without one.
        let filter = if self.archived_view { local::Filter::All } else { self.filter };
        self.chats
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (c.archived == self.archived_view || !q.is_empty())
                    && (!q.is_empty() || self.local.shows(filter, c, now))
                    && (q.is_empty()
                    || c.name.to_lowercase().contains(&q)
                    || (digits.len() >= 3 && c.jid.contains(&digits)))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Chat `jid`, found through an index built once per change of the list.
    pub fn chat(&self, jid: &str) -> Option<&Chat> {
        let key = (self.chats_rev, self.chats.len(), self.chats.as_ptr() as usize);
        let fresh = self.caches.chat_index.borrow().as_ref().is_some_and(|(k, _)| *k == key);
        if !fresh {
            let index = self.chats.iter().enumerate().map(|(i, c)| (c.jid.clone(), i)).collect();
            *self.caches.chat_index.borrow_mut() = Some((key, Rc::new(index)));
        }
        let i = self.caches.chat_index.borrow().as_ref().and_then(|(_, m)| m.get(jid).copied())?;
        self.chats.get(i).filter(|c| c.jid == jid)
    }

    pub fn is_open(&self, jid: &str) -> bool {
        self.open.as_ref().is_some_and(|o| o.jid == jid)
    }

    /// Opens a chat. `insert` puts the caret in the composer; otherwise Normal mode browses it.
    pub fn open_chat(&mut self, jid: String, name: String, insert: bool, tx: &mut Tx) {
        self.show_chat(jid, name, insert, false, tx);
    }

    /// Opens a chat to look at it only: nothing is marked read, here or on WhatsApp, until the
    /// user types in it or marks it read.
    pub fn peek_chat(&mut self, jid: String, name: String, tx: &mut Tx) {
        self.show_chat(jid, name, false, true, tx);
    }

    /// Reads the chat that was only looked at: its unread count goes and WhatsApp hears of it.
    pub fn read_peeked(&mut self, tx: &mut Tx) {
        let Some(jid) = self.open.as_ref().map(|o| o.jid.clone()).filter(|_| std::mem::take(&mut self.peeking)) else { return };
        self.send(Command::Open { jid: jid.clone() });
        if let Some(c) = self.chats.iter_mut().find(|c| c.jid == jid) {
            c.unread = 0;
        }
        self.chats_rev += 1;
        notify::clear(&jid);
        self.chat_seen(&jid, tx);
    }

    fn show_chat(&mut self, jid: String, name: String, insert: bool, peek: bool, tx: &mut Tx) {
        // Opened for real while it was only looked at: now it's read.
        if self.is_open(&jid) && !peek {
            self.read_peeked(tx);
        }
        if !self.is_open(&jid) {
            self.close_schedule();
            let left = self.take_composer();
            if let Some(prev) = &self.open {
                self.keep_draft(prev.jid.clone(), left);
            }
            let draft = self.drafts.remove(&jid).unwrap_or_default();
            self.restore_composer(draft);
            if let Some(prev) = &self.open {
                self.msg_cache.put(prev.jid.clone(), std::mem::take(&mut self.messages));
                self.last_chat = Some(prev.jid.clone());
            }
            self.ask = None;
            self.messages = self.msg_cache.take(&jid).unwrap_or_default();
            self.msg_range = 0..0;
            self.msel = None;
            self.viewer = None;
            self.marks.clear();
            self.fetch_asked.clear();
            // A voice message of the chat left stops, and its decoded sound goes.
            self.voice = None;
            self.peeking = peek;
            self.send(if peek { Command::Peek { jid: jid.clone() } } else { Command::Open { jid: jid.clone() } });
            if jid.ends_with("@g.us") {
                self.send(Command::Members { jid: jid.clone() });
            }
            self.unread_mark = None;
            self.below = 0;
            self.unread_pending = 0;
            self.older = find::Older::Idle;
            self.detached = false;
            self.jump = None;
            if let Some(c) = self.chats.iter_mut().find(|c| c.jid == jid) {
                // A peek keeps the count; the line above the unread messages shows either way.
                self.unread_pending = if peek { c.unread } else { std::mem::take(&mut c.unread) };
            }
            self.chats_rev += 1;
            tx.set_title(format!("{} – Keely", format::name(&name, self.sensor)));
            if !peek {
                notify::clear(&jid);
                self.chat_seen(&jid, tx);
            }
            self.open = Some(Open { jid, name });
            self.sync_images();
            // Without this the rows grow in from nothing, and a long message takes seconds.
            tx.settle();
            tx.scroll_to_bottom_instant("messages");
        }
        if let Some(p) = self.visible().iter().position(|&i| self.is_open(&self.chats[i].jid)) {
            self.cursor = p;
        }
        let picked = self.attach_forward(tx);
        // In the Simple style an open chat is always ready to type in. A peek never is: typing
        // is what reads it.
        if !peek && (insert || picked || self.style.is_simple()) {
            self.insert_composer(tx);
        } else {
            self.normal(Pane::Chat, tx);
        }
    }

    /// Leaves the open chat for the welcome screen, keeping its draft and messages for later.
    pub fn close_chat(&mut self, tx: &mut Tx) {
        self.close_schedule();
        let Some(prev) = self.open.take() else { return };
        self.peeking = false;
        self.marks.clear();
        let left = self.take_composer();
        self.keep_draft(prev.jid.clone(), left);
        self.msg_cache.put(prev.jid, std::mem::take(&mut self.messages));
        self.msg_range = 0..0;
        self.msel = None;
        self.viewer = None;
        self.send(Command::Open { jid: String::new() });
        tx.set_title("Keely");
        self.normal(Pane::List, tx);
    }

    pub fn insert_composer(&mut self, tx: &mut Tx) {
        if self.open.is_none() {
            return;
        }
        // Starting to write in a chat reads it.
        self.read_peeked(tx);
        self.mode = Mode::Insert;
        self.pane = Pane::Chat;
        tx.focus("composer", false);
    }

    pub fn insert_search(&mut self, tx: &mut Tx) {
        self.sched_view = false;
        self.themes.open = false;
        self.close_shelf();
        self.mode = Mode::Insert;
        self.pane = Pane::List;
        self.search.set_selection(0, self.search.text.len());
        tx.focus("search", false);
    }

    /// Leaves any field for Normal mode on `pane`.
    pub fn normal(&mut self, pane: Pane, tx: &mut Tx) {
        self.mode = Mode::Normal;
        self.pane = if self.open.is_none() { Pane::List } else { pane };
        self.pending.clear();
        if self.pane == Pane::Chat && self.msel.is_none_or(|i| i >= self.messages.len()) {
            self.select_last();
        }
        tx.blur();
    }

    /// Where focus goes once something closes: the composer in the Simple style, else Normal mode.
    pub fn rest(&mut self, pane: Pane, tx: &mut Tx) {
        if self.style.is_simple() && pane == Pane::Chat && self.open.is_some() {
            self.insert_composer(tx);
        } else {
            self.normal(pane, tx);
        }
    }

    /// Selects the newest message, where Normal mode starts. The Simple style has no resting
    /// selection: only what was asked for is marked.
    fn select_last(&mut self) {
        self.msel = if self.style.is_simple() { None } else { self.messages.len().checked_sub(1) };
    }

    /// Changes how the keyboard works and remembers it.
    pub fn choose_style(&mut self, style: Style, tx: &mut Tx) {
        self.style = style;
        self.pending.clear();
        self.msel = None;
        self.save_settings(tx);
    }

    fn save_settings(&mut self, tx: &mut Tx) {
        let now = settings::Settings { style: self.style, theme: self.themes.active.clone() };
        if let Some(path) = &self.settings
            && settings::save(path, &now).is_err()
        {
            self.notify("Couldn't save the setting", tx);
        }
    }

    /// A field gained or lost focus by any means (keys or the pointer): keep the mode in step.
    pub fn field_focus(&mut self, pane: Pane, on: bool) {
        if on {
            self.mode = Mode::Insert;
            self.pane = pane;
        } else if self.mode == Mode::Insert && self.pane == pane {
            self.mode = Mode::Normal;
            if pane == Pane::Chat && (self.msel.is_none() || self.style.is_simple()) {
                self.select_last();
            }
        }
    }

    /// The chat pictures something on screen may show: the rows of the chat list in view and
    /// near it, the open chat, and the chats the overview, a search or a side list names.
    fn wanted_avatars(&self) -> std::collections::HashSet<String> {
        let visible = self.visible();
        let end = (self.list_range.end + AVATAR_MARGIN).min(visible.len()).max(AVATAR_MARGIN.min(visible.len()));
        let start = self.list_range.start.saturating_sub(AVATAR_MARGIN).min(end);
        let mut jids: Vec<&str> = visible[start..end].iter().map(|&i| self.chats[i].jid.as_str()).collect();
        jids.extend(self.open.as_ref().map(|o| o.jid.as_str()));
        if self.open.is_none() {
            let ov = self.overview();
            jids.extend(ov.targets().map(|j| self.chat(j).map_or("", |c| c.jid.as_str())));
        }
        jids.extend(self.hits.iter().map(|h| h.jid.as_str()));
        jids.extend(self.scheduled.iter().map(|m| m.jid.as_str()));
        if self.shelf.is_some() {
            jids.extend(self.local.saved.iter().map(|m| m.jid.as_str()));
            jids.extend(self.local.snoozed.keys().map(String::as_str));
        }
        let mut paths: std::collections::HashSet<String> =
            jids.into_iter().filter_map(|j| self.chat(j)).filter(|c| !c.avatar.is_empty()).map(|c| c.avatar.clone()).collect();
        // In a group, the pictures of the people who wrote the messages in view.
        if self.open.as_ref().is_some_and(|o| ui::is_group(&o.jid)) {
            paths.extend(self.messages[self.msgs_near()].iter().filter_map(|m| self.faces.get(&m.sender)).cloned());
        }
        paths
    }

    /// The messages in view and a few around them; before the list reports its range, the newest.
    fn msgs_near(&self) -> std::ops::Range<usize> {
        let n = self.messages.len();
        let end = if self.msg_range.is_empty() { n } else { (self.msg_range.end + 8).min(n) };
        let start = if self.msg_range.is_empty() { n.saturating_sub(12) } else { self.msg_range.start.saturating_sub(8).min(end) };
        start..end
    }

    /// Photos in view that aren't on disk yet are asked for, each once: the rest of the chat
    /// downloads nothing until it's scrolled to.
    fn fetch_near(&mut self) {
        let Some(open) = &self.open else { return };
        for m in &self.messages[self.msgs_near()] {
            if m.is_media() && m.file.is_empty() && self.fetch_asked.insert(m.id.clone())
                && let Some(b) = &self.bridge
            {
                b.send(Command::Fetch { jid: open.jid.clone(), id: m.id.clone() });
            }
        }
    }

    /// Loads the photos the open chat shows that aren't loaded yet.
    fn sync_images(&mut self) {
        self.fetch_near();
        let Some(cache) = &self.cache else { return };
        if let Some(v) = &mut self.viewer
            && v.image.is_none()
            && let Some(path) = self.messages.get(v.idx).and_then(Msg::image_path)
        {
            v.image = Some(cache.file(path, 2400.0, 2.0));
        }
        // Only the pictures something on screen may show are decoded: a long chat list costs
        // what its visible rows do.
        let wanted = self.wanted_avatars();
        for path in &wanted {
            if !self.avatars.contains_key(path) {
                self.avatars.insert(path.clone(), cache.file_scaled(path, 48.0, 2.0));
            }
        }
        if self.avatars.len() > wanted.len() + AVATARS_KEPT {
            self.avatars.retain(|k, _| wanted.contains(k));
        }
        // Photos near the visible messages are decoded; the rest wait until scrolled to.
        // Before the list reports its range, take the newest ones.
        let n = self.messages.len();
        let near = if self.msg_range.is_empty() {
            n.saturating_sub(12)..n
        } else {
            // The range can still be the last list's, longer than these messages.
            let end = (self.msg_range.end + 8).min(n);
            self.msg_range.start.saturating_sub(8).min(end)..end
        };
        // Keep few decoded photos: those near view, and the newest of chats left lately.
        if self.imgs.len() > PHOTOS_KEPT {
            let live: std::collections::HashSet<&str> = self.messages[near.clone()]
                .iter()
                .filter_map(Msg::image_path)
                .chain(self.msg_cache.paths().take(PHOTOS_KEPT / 3))
                .collect();
            self.imgs.retain(|k, _| live.contains(k.as_str()));
        }
        for m in &self.messages[near] {
            let Some(path) = m.image_path() else { continue };
            if !self.imgs.contains_key(path) {
                let img = if m.kind == "sticker" { cache.file(path, 170.0, 2.0) } else { cache.file_scaled(path, 330.0, 2.0) };
                self.imgs.insert(path.to_owned(), img);
            }
        }
    }

    /// Opens the photo of message `idx` full size.
    pub fn view_photo(&mut self, idx: usize) {
        let Some(m) = self.messages.get(idx) else { return };
        if !m.is_media() {
            return;
        }
        let image = match (&self.cache, m.image_path()) {
            (Some(cache), Some(path)) => Some(cache.file(path, 2400.0, 2.0)),
            _ => None,
        };
        self.msel = Some(idx);
        self.viewer = Some(Viewer { idx, image });
    }

    /// Moves the viewer to the previous (`-1`) or next (`+1`) photo in the chat.
    pub fn step_photo(&mut self, delta: isize) {
        let Some(v) = &self.viewer else { return };
        let mut i = v.idx as isize + delta;
        while i >= 0 && (i as usize) < self.messages.len() {
            if self.messages[i as usize].is_media() {
                self.view_photo(i as usize);
                return;
            }
            i += delta;
        }
    }

    /// Opens a link from a message in the browser.
    pub fn open_link(&mut self, link: &str, tx: &mut Tx) {
        let url = if link.starts_with("www.") { format!("https://{link}") } else { link.to_owned() };
        if tx.open_url(&url).is_err() {
            self.notify("Can't open the link", tx);
        }
    }

    /// Calls the open personal chat through the official WhatsApp app.
    #[cfg(target_os = "macos")]
    pub fn call(&mut self, video: bool, tx: &mut Tx) {
        let Some(open) = &self.open else { return };
        let Some(phone) = open.jid.strip_suffix("@s.whatsapp.net") else { return };
        if !call::start(phone, &open.name, video) {
            self.notify("Can't open WhatsApp", tx);
        }
    }

    /// `Space x`: opens the first link in the selected message.
    pub fn open_selected_link(&mut self, tx: &mut Tx) {
        let Some(m) = self.msel.and_then(|i| self.messages.get(i)) else { return };
        match format::links(&m.text).into_iter().next() {
            Some(link) => self.open_link(&link, tx),
            None => self.notify("No link in this message", tx),
        }
    }

    /// The "@query" being typed before the caret in a group's composer, with where its "@" is.
    pub fn mention_query(&self) -> Option<(usize, String)> {
        let open = self.open.as_ref()?;
        if !open.jid.ends_with("@g.us") || self.mention_off || self.mode != Mode::Insert || self.pane != Pane::Chat {
            return None;
        }
        let caret = self.draft.focus.min(self.draft.text.len());
        let before = self.draft.text.get(..caret)?;
        let at = before.rfind('@')?;
        let q = &before[at + 1..];
        let glued = before[..at].chars().next_back().is_some_and(|c| !c.is_whitespace());
        (!glued && !q.contains(char::is_whitespace) && q.chars().count() <= 30).then(|| (at, q.to_lowercase()))
    }

    /// Members matching the "@query", at most six.
    pub fn mention_matches(&self) -> Vec<&Member> {
        let (Some((_, q)), Some(open)) = (self.mention_query(), &self.open) else { return Vec::new() };
        self.members
            .get(&open.jid)
            .map(|ms| ms.iter().filter(|m| m.name.to_lowercase().contains(&q) || m.jid.starts_with(&q)).take(6).collect())
            .unwrap_or_default()
    }

    /// Puts the highlighted member in place of the "@query".
    pub fn pick_mention(&mut self) -> bool {
        let Some((at, _)) = self.mention_query() else { return false };
        let Some(m) = self.mention_matches().get(self.mention_cursor).copied().cloned() else { return false };
        let caret = self.draft.focus.min(self.draft.text.len());
        let mut text = self.draft.text.clone();
        let tag = format!("@{} ", m.name);
        text.replace_range(at..caret, &tag);
        self.draft.replace_text(text);
        self.draft.set_caret(at + tag.len());
        self.tagged.push(m);
        self.mention_cursor = 0;
        true
    }

    /// The people tagged in `text` as "@Name", picked or typed, from the open group's members.
    /// Each tag is rewritten to the member's exact name so the bridge can find it.
    pub fn take_tags(&mut self, text: &mut String) -> Vec<Member> {
        let mut known: Vec<Member> = self.open.as_ref().and_then(|o| self.members.get(&o.jid)).cloned().unwrap_or_default();
        for m in std::mem::take(&mut self.tagged) {
            if !known.iter().any(|k| k.jid == m.jid) {
                known.push(m);
            }
        }
        let (out, tags) = find_tags(text, known);
        *text = out;
        tags
    }

    /// Opens the file picker; picked files wait above the composer.
    pub fn pick_files(&mut self, tx: &mut Tx) {
        if self.open.is_none() {
            return;
        }
        let options = rune::FileDialogOptions { title: "Send files".into(), ..Default::default() };
        tx.open_files(options, |s: &mut State, result, tx: &mut Tx| {
            if let Ok(Some(files)) = result {
                s.add_files(&files, tx);
            }
        });
    }

    pub fn add_files(&mut self, files: &[std::path::PathBuf], tx: &mut Tx) {
        if self.open.is_none() {
            return;
        }
        if self.forward.is_some() {
            self.notify("Send the forward first", tx);
            return;
        }
        for f in files.iter().filter(|f| f.is_file()) {
            if !self.attachments.contains(f) {
                self.attachments.push(f.clone());
            }
        }
        if let Some(last) = self.attachments.len().checked_sub(1) {
            tx.scroll_into_view(format!("att/{last}"));
        }
        self.insert_composer(tx);
    }

    /// A paste into the composer. Copied files attach as they are. A copied picture with no
    /// text beside it, or only its link, is saved as a PNG and attached. Text is left to the
    /// editor: `false`.
    pub fn paste_into_composer(&mut self, content: &rune::ClipboardContent, tx: &mut Tx) -> bool {
        if !content.files().is_empty() {
            self.add_files(content.files(), tx);
            return true;
        }
        let text = content.text().trim();
        let only_link = text.starts_with("http") && !text.contains(char::is_whitespace);
        let Some(image) = content.image().filter(|_| text.is_empty() || only_link) else { return false };
        match save_pasted(image.png()) {
            Ok(path) => self.add_files(&[path], tx),
            Err(_) => self.notify("Couldn't paste the image", tx),
        }
        true
    }

    /// Previews a video or document, downloading it first if needed.
    pub fn view_file(&mut self, idx: usize, tx: &mut Tx) {
        let (Some(open), Some(m)) = (&self.open, self.messages.get(idx)) else { return };
        if !m.file.is_empty() {
            let m = m.clone();
            self.show_file(&m.file, &m.line(), tx);
            return;
        }
        let (jid, id) = (open.jid.clone(), m.id.clone());
        self.downloading.insert(id.clone());
        self.download_since = Some(Instant::now());
        // Its badge breathes until the file is there.
        self.send(Command::Download { jid, id });
        tx.wake_after(Duration::from_millis(33));
    }

    /// Shows `file` under `title` in Quick Look on macOS, and in the system's app elsewhere.
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    fn show_file(&mut self, file: &str, title: &str, tx: &mut Tx) {
        #[cfg(target_os = "macos")]
        if !preview::show(file, title) {
            self.notify("Can't open the file", tx);
        }
        #[cfg(not(target_os = "macos"))]
        self.open_in_app(file, tx);
    }

    /// Opens a downloaded file in the system's app.
    pub fn open_in_app(&mut self, file: &str, tx: &mut Tx) {
        if tx.open_path(file).is_err() {
            self.notify("Can't open the file", tx);
        }
    }

    pub fn toggle_sensor(&mut self, tx: &mut Tx) {
        self.sensor = !self.sensor;
        self.peek = None;
        if let Some(o) = &self.open {
            tx.set_title(format!("{} – Keely", format::name(&o.name, self.sensor)));
        }
        self.notify(if self.sensor { "Sensor on" } else { "Sensor off" }, tx);
    }

    /// Sensor mode: whether `jid`'s profile photo shows, as it does for the open chat and the
    /// one under the list cursor or the pointer.
    pub fn chat_focused(&self, jid: &str) -> bool {
        !self.sensor
            || self.is_open(jid)
            || (self.pane == Pane::List && self.cursor_chat().is_some_and(|(j, _)| j == jid))
            || self.revealed(&format!("chat/{jid}"))
    }

    /// Whether `key` shows unblurred: sensor off, the pointer over it, or it's the selection.
    pub fn revealed(&self, key: &str) -> bool {
        !self.sensor || self.peek.as_deref() == Some(key)
    }

    /// Copies the selected message: the photo of a photo or sticker, else the text.
    pub fn yank(&mut self, tx: &mut Tx) {
        match self.msel {
            Some(i) if self.messages.get(i).is_some_and(Msg::is_media) => self.copy_photo(i, tx),
            _ => self.copy_text(tx),
        }
    }

    /// Copies the full photo of message `idx`, once decoded (see `poll`).
    pub fn copy_photo(&mut self, idx: usize, tx: &mut Tx) {
        let Some(m) = self.messages.get(idx).filter(|m| m.is_media()) else { return };
        let (Some(cache), false) = (&self.cache, m.file.is_empty()) else {
            self.notify("Photo not downloaded yet", tx);
            return;
        };
        self.copying = Some(cache.file(&m.file, 2400.0, 2.0));
    }

    /// Hands a decoded `copying` photo to the clipboard. Whether something changed.
    fn finish_copy(&mut self, tx: &mut Tx) -> bool {
        let Some(img) = &self.copying else { return false };
        if img.error().is_some() {
            self.copying = None;
            self.notify("Couldn't copy the photo", tx);
        } else if img.is_ready() {
            tx.copy_image_then(img, |s: &mut State, res, tx| {
                s.notify(if res.is_ok() { "Photo copied" } else { "Couldn't copy the photo" }, tx)
            });
            self.copying = None;
        } else {
            return false;
        }
        true
    }

    pub fn copy_text(&mut self, tx: &mut Tx) {
        if let Some(m) = self.msel.and_then(|i| self.messages.get(i))
            && !m.text.is_empty()
            && !m.is_event()
        {
            // The message flashes: what was copied shows where it is.
            let (text, id) = (m.text.clone(), m.id.clone());
            tx.copy(text);
            self.flash(&id, tx);
        }
    }

    /// Opens the chat at `i` in the filtered list.
    pub fn open_visible(&mut self, i: usize, insert: bool, tx: &mut Tx) {
        let visible = self.visible();
        if i >= visible.len() {
            return self.open_extra(i - visible.len(), insert, tx);
        }
        if let Some(&ci) = visible.get(i) {
            self.cursor = i;
            let c = &self.chats[ci];
            let (jid, name) = (c.jid.clone(), c.name.clone());
            // A search has done its work once its chat opens: the whole list comes back.
            self.search.clear();
            self.open_chat(jid, name, insert, tx);
        }
    }

    /// Empties the search and puts the cursor back on the open chat.
    pub fn clear_search(&mut self) {
        self.search.clear();
        self.cursor = self.visible().iter().position(|&i| self.is_open(&self.chats[i].jid)).unwrap_or(0);
    }

    /// Switches to the chat that was open before this one.
    pub fn alternate_chat(&mut self, tx: &mut Tx) {
        let Some(jid) = self.last_chat.clone().filter(|j| !self.is_open(j)) else {
            self.notify("No previous chat", tx);
            return;
        };
        let name = self.chat(&jid).map(|c| c.name.clone()).unwrap_or_default();
        let insert = self.mode == Mode::Insert;
        self.open_chat(jid, name, insert, tx);
    }

    /// Opens chat number `n` of the list, from 1.
    pub fn open_nth(&mut self, n: usize, tx: &mut Tx) {
        let insert = self.mode == Mode::Insert || self.style.is_simple();
        self.clear_search();
        self.open_visible(n.saturating_sub(1), insert, tx);
    }

    /// Starts editing your newest message, if it still can be edited.
    pub fn edit_last(&mut self, tx: &mut Tx) -> bool {
        let Some(i) = self.messages.iter().rposition(|m| m.from_me && !m.is_event()) else { return false };
        if !self.can_edit(i) {
            return false;
        }
        self.start_edit(i, tx);
        true
    }

    /// Moves to the next (`+1`) or previous (`-1`) chat and opens it.
    pub fn step_chat(&mut self, delta: isize, tx: &mut Tx) {
        let visible = self.visible();
        if visible.is_empty() {
            return;
        }
        let cur = self
            .open
            .as_ref()
            .and_then(|o| visible.iter().position(|&i| self.chats[i].jid == o.jid))
            .map_or(if delta > 0 { -1 } else { 0 }, |p| p as isize);
        let next = (cur + delta).clamp(0, visible.len() as isize - 1) as usize;
        self.open_visible(next, false, tx);
    }

    pub fn next_unread(&mut self, tx: &mut Tx) {
        let visible = self.visible();
        let unread: Vec<bool> = visible.iter().map(|&i| (self.chats[i].unread > 0 || self.chats[i].marked_unread) && !self.is_open(&self.chats[i].jid)).collect();
        let from = visible.iter().position(|&i| self.is_open(&self.chats[i].jid)).map_or(0, |p| p + 1);
        if let Some(i) = keys::next_after(&unread, from) {
            self.open_visible(i, false, tx);
        } else {
            self.notify("No unread chats", tx);
        }
    }

    pub fn send_draft(&mut self, tx: &mut Tx) {
        // "/+word text" saves a reply instead of sending one.
        if self.attachments.is_empty() && self.forward.is_none() && self.editing.is_none() && self.run_typed(tx) {
            return;
        }
        let text = self.draft.text.trim().to_owned();
        let Some(open) = &self.open else { return };
        if let Some(f) = self.forward.clone() {
            if !matches!(self.conn, Conn::Ready) {
                self.notify("Not connected. Messages can't be sent yet.", tx);
                return;
            }
            // What was sent before goes first, and the text follows the last message forwarded.
            let jid = open.jid.clone();
            self.flush_held(tx);
            let ids: Vec<String> = std::iter::once(f.id).chain(f.more).collect();
            let last = ids.len() - 1;
            for (i, id) in ids.into_iter().enumerate() {
                self.send(Command::Forward { jid: jid.clone(), from: f.from.clone(), id, text: if i == last { text.clone() } else { String::new() } });
            }
            self.take_composer();
            tx.scroll_to_bottom("messages");
            return;
        }
        if !self.attachments.is_empty() {
            if !matches!(self.conn, Conn::Ready) {
                self.notify("Not connected. Files can't be sent yet.", tx);
                return;
            }
            // The draft becomes the first file's caption, as in WhatsApp.
            let jid = open.jid.clone();
            self.flush_held(tx);
            let mut reply = self.reply.take().unwrap_or_default();
            let mut caption = text;
            let mut mentions = self.take_tags(&mut caption);
            for path in std::mem::take(&mut self.attachments) {
                let path = path.to_string_lossy().into_owned();
                let (text, mentions) = (std::mem::take(&mut caption), std::mem::take(&mut mentions));
                self.send(Command::SendFile { jid: jid.clone(), path, text, reply: std::mem::take(&mut reply), mentions });
            }
            self.draft.clear();
            tx.scroll_to_bottom("messages");
            return;
        }
        if text.is_empty() {
            // While a message waits, a double Enter on the empty composer sends it now.
            let waiting = self.held.as_ref().is_some_and(|(h, _)| h.jid == open.jid) && self.editing.is_none();
            let now = Instant::now();
            if waiting && organize::is_double_enter(self.last_enter, now) {
                self.flush_held(tx);
                self.last_enter = None;
            } else {
                self.last_enter = waiting.then_some(now);
            }
            return;
        }
        if !matches!(self.conn, Conn::Ready) {
            self.notify("Not connected. Messages can't be sent yet.", tx);
            return;
        }
        let jid = open.jid.clone();
        match self.editing.take() {
            Some(id) => {
                let mut text = text;
                let mentions = self.take_tags(&mut text);
                self.flush_held(tx);
                self.send(Command::Edit { jid, id, text, mentions });
            }
            None => {
                let reply = self.reply.take().unwrap_or_default();
                let link = self.link_to_send(&text);
                let mut text = text;
                let mentions = self.take_tags(&mut text);
                self.send_text(local::Held { jid, text, reply, mentions, link }, tx);
            }
        }
        self.draft.clear();
        tx.scroll_to_bottom("messages");
    }

    /// The number typed in the search, when it reads as one and no chat matches it.
    pub fn new_number(&self) -> Option<String> {
        format::phone_query(&self.search.text).filter(|_| self.visible().is_empty())
    }

    /// Looks the typed number up on WhatsApp; `Event::Resolved` opens its chat.
    pub fn start_new_chat(&mut self, tx: &mut Tx) {
        let Some(phone) = self.new_number().filter(|_| !self.checking) else { return };
        self.checking = true;
        self.send(Command::Start { phone });
        tx.instant();
    }

    pub fn relink(&mut self) {
        self.conn = Conn::Connecting;
        self.send(Command::Relink);
    }

    pub fn logout(&mut self, tx: &mut Tx) {
        self.send(Command::Logout);
        self.ask = None;
        self.help_view = false;
        self.last_chat = None;
        self.contacts.clear();
        self.hits.clear();
        self.voice = None;
        self.close_shelf();
        self.marks.clear();
        self.held = None;
        self.open = None;
        self.linked = false;
        self.chats.clear();
        self.messages.clear();
        self.msg_cache.clear();
        self.imgs.clear();
        self.viewer = None;
        self.take_composer();
        self.picking = None;
        self.drafts.clear();
        self.scheduled.clear();
        self.scheduling = false;
        self.sched_edit = None;
        self.conn = Conn::Connecting;
        tx.set_title("Keely");
    }

    pub fn notify(&mut self, text: impl Into<String>, tx: &mut Tx) {
        self.toast = Some((text.into(), Instant::now() + TOAST_FOR));
        tx.wake_after(TOAST_FOR);
    }

    pub fn set_focused(&mut self, on: bool) {
        if self.focused != on {
            self.focused = on;
            if let (true, false, Some(open)) = (on, self.peeking, &self.open) {
                notify::clear(&open.jid);
            }
            self.send(Command::Focus { on });
        }
    }

    fn apply(&mut self, ev: Event, tx: &mut Tx) {
        match ev {
            Event::State { state, qr, linked } => {
                let was = std::mem::discriminant(&self.conn);
                self.conn = match state.as_str() {
                    "qr" => match qr::Qr::encode(&qr) {
                        Some(code) => Conn::Qr(code),
                        None => Conn::QrExpired,
                    },
                    "qr_expired" => Conn::QrExpired,
                    "connecting" => {
                        if linked && !self.linked {
                            self.linked = true;
                            self.normal(Pane::List, tx);
                        }
                        Conn::Connecting
                    }
                    "ready" => {
                        if !std::mem::replace(&mut self.linked, true) && self.open.is_none() {
                            self.normal(Pane::List, tx);
                        }
                        Conn::Ready
                    }
                    _ => Conn::Offline,
                };
                if !matches!(self.conn, Conn::Ready | Conn::Offline | Conn::Connecting) {
                    self.linked = false;
                }
                if std::mem::discriminant(&self.conn) != was {
                    self.conn_since = Instant::now();
                }
            }
            Event::Chats { chats } => {
                self.chats = chats;
                self.chats_rev += 1;
                if let Some(o) = &mut self.open
                    && let Some(c) = self.chats.iter_mut().find(|c| c.jid == o.jid)
                {
                    o.name.clone_from(&c.name);
                    if self.focused && !self.peeking {
                        c.unread = 0;
                    }
                }
                self.cursor = self.cursor.min(self.visible().len().saturating_sub(1));
                self.sync_images();
                self.chats_changed(tx);
            }
            Event::History { jid, messages } => {
                if self.is_open(&jid) {
                    let viewing = self.viewer.as_ref().and_then(|v| self.messages.get(v.idx)).map(|m| m.id.clone());
                    self.messages = messages;
                    self.older = find::Older::Idle;
                    self.detached = false;
                    self.jump = None;
                    let unread = std::mem::take(&mut self.unread_pending);
                    if let Some(first) = unread_start(&self.messages, unread) {
                        self.unread_mark = Some((self.messages[first].id.clone(), unread));
                    }
                    // The photo open keeps its message; its index moves with the new list.
                    match viewing.and_then(|id| self.messages.iter().position(|m| m.id == id)) {
                        Some(i) => self.viewer.iter_mut().for_each(|v| v.idx = i),
                        None => self.viewer = None,
                    }
                    if self.mode == Mode::Normal && self.pane == Pane::Chat {
                        self.select_last();
                    }
                    self.sync_images();
                    tx.settle();
                    tx.scroll_to_bottom_instant("messages");
                }
            }
            Event::Msg { jid, msg, new, mention } => {
                // Notify unless the chat is in front of you; a revoked or empty message says nothing.
                let elsewhere = !self.focused || !self.is_open(&jid) || self.peeking;
                if new && elsewhere && msg.kind != "revoked" && self.local.rings(&jid, mention, &msg.text, organize::hour()) {
                    notify::post(self.chat(&jid), &jid, &msg, self.sensor);
                }
                if new && elsewhere && mention {
                    self.mentioned(&jid, tx);
                }
                self.typing.remove(&jid);
                if !self.is_open(&jid) {
                    if let Some(msgs) = self.msg_cache.get_mut(&jid) {
                        cache::upsert(msgs, msg);
                    }
                    return;
                }
                match self.messages.iter().rposition(|m| m.id == msg.id) {
                    Some(i) => {
                        // A file asked for shows once its download lands; a voice message plays.
                        let landed = !msg.file.is_empty() && self.messages[i].file.is_empty() && self.downloading.remove(&msg.id);
                        if landed && !msg.is_audio() {
                            self.show_file(&msg.file, &msg.line(), tx);
                        }
                        let play = landed && msg.is_audio();
                        self.messages[i] = msg;
                        if play {
                            self.play_voice(i, tx);
                        }
                    }
                    // Far back in the chat: a new message doesn't join what's shown there.
                    None if self.detached => {
                        if msg.from_me {
                            self.go_latest(tx);
                        } else {
                            self.below += 1;
                        }
                    }
                    None => {
                        let mine = msg.from_me;
                        let at_end = self.msel.is_some_and(|i| i + 1 == self.messages.len());
                        // Reading further up: the message is counted, not scrolled to.
                        if !mine && self.msg_range.end < self.messages.len() {
                            self.below += 1;
                        }
                        if mine {
                            self.unread_mark = None;
                            self.below = 0;
                        }
                        self.messages.push(msg);
                        if at_end {
                            self.msel = Some(self.messages.len() - 1);
                        }
                        if mine {
                            tx.scroll_to_bottom("messages");
                        }
                    }
                }
                self.sync_images();
            }
            Event::Typing { jid, on, name } => {
                if on {
                    self.typing.insert(jid, (name, Instant::now() + TYPING_FOR));
                    tx.wake_after(TYPING_FOR);
                } else {
                    self.typing.remove(&jid);
                }
            }
            Event::Older { jid, messages, more } => self.older(jid, messages, more),
            Event::Around { jid, id, messages, newer } => self.around(jid, id, messages, newer, tx),
            Event::Found { query, items } => self.found(query, items),
            Event::Contacts { items } => self.contacts = items,
            Event::Gallery { jid, part, items } => self.gallery_arrived(jid, part, items),
            Event::Resolved { jid, name } => {
                self.checking = false;
                self.search.clear();
                self.open_chat(jid, name, true, tx);
            }
            Event::Members { jid, members } => {
                self.members.insert(jid, members);
            }
            Event::Faces { items } => {
                for (jid, path) in items {
                    if path.is_empty() {
                        self.faces.remove(&jid);
                    } else {
                        self.faces.insert(jid, path);
                    }
                }
            }
            Event::Deleted { jid, id } => {
                if let Some(msgs) = self.msg_cache.get_mut(&jid) {
                    msgs.retain(|m| m.id != id);
                }
                if self.is_open(&jid)
                    && let Some(i) = self.messages.iter().position(|m| m.id == id)
                {
                    self.messages.remove(i);
                    self.viewer = None;
                    if let Some(sel) = self.msel {
                        self.msel = self.messages.len().checked_sub(1).map(|last| sel.min(last));
                    }
                }
            }
            Event::Scheduled { items } => self.set_scheduled(items, tx),
            Event::ThemeResults { query, items } => self.theme_results(query, items),
            Event::ThemesAdded { themes } => self.themes_added(themes, tx),
            Event::ThemeFailed { text } => self.theme_failed(text, tx),
            Event::Draft(req) => self.agent_draft(req, tx),
            Event::Local(req) => self.agent_local(req, tx),
            Event::LinkPreview { link, title, description, image, failed } => {
                self.link_loaded(&link, title, description, &image, failed);
            }
            Event::Error { text } => {
                self.checking = false;
                self.notify(text, tx);
            }
        }
    }
}

/// Where the unread messages of a chat start: the `unread` newest ones, when they are all
/// someone else's. `None` when there are none, or more than what's loaded.
fn unread_start(messages: &[Msg], unread: u32) -> Option<usize> {
    let first = messages.len().checked_sub(unread as usize).filter(|_| unread > 0)?;
    messages[first..].iter().all(|m| !m.from_me).then_some(first)
}

/// Runs at frame start: loads photos, notices decoded ones, and clears an expired toast.
/// Finds "@Name" tags of `members` in `text`, ignoring case, longest names first so "@Jordan Lee"
/// wins over "@Jordan". Returns the text with each tag spelled as the member's name, and the
/// members tagged, longest names first, as the bridge replaces them in that order.
fn find_tags(text: &str, mut members: Vec<Member>) -> (String, Vec<Member>) {
    members.retain(|m| !m.name.trim().is_empty());
    members.sort_by_key(|m| std::cmp::Reverse(m.name.chars().count()));
    let tag_len = |rest: &str, name: &str| -> Option<usize> {
        let mut end = 0;
        for n in name.chars() {
            let c = rest[end..].chars().next()?;
            if !c.to_lowercase().eq(n.to_lowercase()) {
                return None;
            }
            end += c.len_utf8();
        }
        rest[end..].chars().next().is_none_or(|c| !c.is_alphanumeric()).then_some(end)
    };
    let (mut out, mut tagged) = (String::with_capacity(text.len()), vec![false; members.len()]);
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let glued = text[..i].chars().next_back().is_some_and(char::is_alphanumeric);
        let hit = (c == '@' && !glued).then(|| members.iter().enumerate().find_map(|(k, m)| tag_len(&text[i + 1..], &m.name).map(|n| (k, n)))).flatten();
        match hit {
            Some((k, n)) => {
                out.push('@');
                out.push_str(&members[k].name);
                tagged[k] = true;
                i += 1 + n;
            }
            None => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    let tags = members.into_iter().zip(tagged).filter_map(|(m, t)| t.then_some(m)).collect();
    (out, tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(jid: &str, name: &str) -> Member {
        Member { jid: jid.into(), name: name.into() }
    }

    #[test]
    fn typed_tags_become_mentions() {
        let ms = vec![member("1@lid", "Jordan"), member("2@lid", "Jordan Lee"), member("3@lid", "Ana")];
        let (text, tags) = find_tags("halo @jordan lee dan @ana, cc @Jordan. mail a@ana.id @anas", ms);
        assert_eq!(text, "halo @Jordan Lee dan @Ana, cc @Jordan. mail a@ana.id @anas");
        let jids: Vec<_> = tags.iter().map(|m| m.jid.as_str()).collect();
        assert_eq!(jids, ["2@lid", "1@lid", "3@lid"]);
    }

    #[test]
    fn the_unread_line_sits_above_the_first_unread_message() {
        let m = |me: bool| Msg { from_me: me, ..Default::default() };
        assert_eq!(unread_start(&[m(true), m(false), m(false)], 2), Some(1));
        assert_eq!(unread_start(&[m(true), m(false)], 0), None);
        assert_eq!(unread_start(&[m(false)], 5), None, "more unread than loaded");
        assert_eq!(unread_start(&[m(false), m(true), m(false)], 2), None, "your own reply means they were read");
    }

    #[test]
    fn no_tags_keeps_text() {
        let (text, tags) = find_tags("harga @50rb", vec![member("1@lid", "Ana")]);
        assert_eq!((text.as_str(), tags.len()), ("harga @50rb", 0));
    }

    fn long(id: &str) -> Msg {
        Msg { id: id.into(), ts: 1_765_850_000, text: "- satu baris dari brief yang panjang\n\n".repeat(120), ..Default::default() }
    }

    /// Opens chat `jid` with a message far taller than the window, as its history arrives.
    fn open_long(rt: &mut rune::Runtime<State>, jid: &str) {
        rt.update(|s, tx| s.open_chat(jid.into(), "Budi".into(), true, tx));
        rt.frame(1.0 / 60.0);
        rt.update(|s, tx| s.apply(Event::History { jid: jid.into(), messages: vec![long(jid)] }, tx));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// The top and bottom edges of message `id`, in the window's points.
    fn edges(rt: &rune::Runtime<State>, id: &str) -> (f32, f32) {
        let key = format!("row/{id}");
        let e = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str())).expect("the row is built");
        (e.rect[1], e.rect[1] + e.rect[3])
    }

    fn app() -> rune::Runtime<State> {
        let state = State { conn: Conn::Ready, linked: true, ..State::default() };
        rune::Runtime::new(state, ui::view, (1080.0, 720.0), rune::Env::new(true, 1.0))
    }

    #[test]
    fn a_message_shows_the_link_preview_it_carries() {
        let mut rt = vim_app();
        rt.update(|s, _| {
            s.messages[0].text = "cek www.a.id".into();
            s.messages[0].link = "www.a.id".into();
            s.messages[0].link_title = "Judul halaman".into();
        });
        rt.frame(1.0 / 60.0);
        // The bubble shows the card, and a press on it opens the link.
        rt.click("link/m1");
        assert_eq!(rt.take_url_requests(), ["https://www.a.id"]);
    }

    #[test]
    fn a_typed_link_shows_its_preview_and_sends_with_it() {
        let mut rt = app();
        rt.update(|s, tx| {
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), true, tx);
            s.draft.replace_text("cek https://a.id/x ya");
            assert!(s.tick_link(tx) && s.link.as_ref().is_some_and(|c| c.link == "https://a.id/x"));
            // A failed load offers another try.
            s.link_loaded("https://a.id/x", String::new(), String::new(), "", true);
        });
        rt.frame(1.0 / 60.0);
        rt.click("link-retry");
        rt.update(|s, tx| {
            assert_eq!(s.link.as_ref().map(|c| c.stage.clone()), Some(linkcard::Stage::Loading));
            s.link_loaded("https://a.id/x", "Post".into(), "About it".into(), "", false);
            s.send_draft(tx);
            assert_eq!(s.held.as_ref().map(|(h, _)| h.link.as_str()), Some("https://a.id/x"));
            s.tick_link(tx);
            assert!(s.link.is_none(), "the sent draft takes its preview along");
            // A closed preview sends the text alone, and stays closed while the link stays.
            s.draft.replace_text("lagi https://a.id/x");
            s.tick_link(tx);
            s.link_loaded("https://a.id/x", "Post".into(), String::new(), "", false);
            s.close_link();
            s.tick_link(tx);
            assert!(s.link.is_none());
            s.send_draft(tx);
            assert_eq!(s.held.as_ref().map(|(h, _)| h.link.as_str()), Some(""));
        });
    }

    #[test]
    fn each_chat_keeps_its_own_unsent_message() {
        let mut rt = app();
        rt.update(|s, tx| {
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), true, tx);
            s.draft.replace_text("buat budi");
            s.attachments = vec!["/etc/hosts".into()];
            s.reply = Some("m1".into());
            s.open_chat("2@s.whatsapp.net".into(), "Ana".into(), true, tx);
            assert!(s.draft.text.is_empty() && s.attachments.is_empty() && s.reply.is_none(), "a file followed to another chat");
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), true, tx);
            assert_eq!((s.draft.text.as_str(), s.attachments.len(), s.reply.as_deref()), ("buat budi", 1, Some("m1")));
        });
    }

    #[test]
    fn an_attached_file_previews_and_its_cross_only_removes_it() {
        let mut rt = app();
        rt.update(|s, tx| {
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), true, tx);
            // Gone since it was attached: the press says so instead of opening anything.
            s.attachments = vec!["/gone/a.jpg".into(), "/gone/b.pdf".into()];
        });
        rt.frame(1.0 / 60.0);
        rt.click("att-x/0");
        rt.frame(1.0 / 60.0);
        rt.update(|s, _| {
            assert_eq!(s.attachments, [std::path::PathBuf::from("/gone/b.pdf")]);
            assert!(s.toast.is_none(), "removing a file also previewed it");
        });
        rt.click("att/0");
        rt.update(|s, _| {
            assert_eq!(s.toast.as_ref().map(|(t, _)| t.as_str()), Some("Can't open the file"));
            assert_eq!(s.attachments.len(), 1);
        });
    }

    #[test]
    fn adding_files_shows_the_last_one() {
        let mut rt = app();
        let dir = std::env::temp_dir().join(format!("keely-tray-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<_> = (0..20).map(|i| dir.join(format!("{i}.jpg"))).collect();
        files.iter().for_each(|f| std::fs::write(f, "").unwrap());
        rt.update(|s, tx| s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), true, tx));
        rt.frame(1.0 / 60.0);
        rt.update(|s, tx| s.add_files(&files, tx));
        for _ in 0..120 {
            rt.frame(1.0 / 60.0);
        }
        let _ = std::fs::remove_dir_all(&dir);
        let els = rt.elements();
        let last = els.iter().find(|e| e.key.as_deref() == Some("att/19")).expect("the last file");
        assert!(last.rect[0] + last.rect[2] <= 1080.0, "the last file is off screen at {:?}", last.rect);
    }

    #[test]
    fn a_forward_goes_through_the_composer() {
        let (budi, ana) = ("1@s.whatsapp.net", "2@s.whatsapp.net");
        let mut rt = app();
        rt.update(|s, tx| {
            s.chats = vec![Chat { jid: ana.into(), name: "Ana".into(), ..Default::default() }];
            s.open_chat(budi.into(), "Budi".into(), false, tx);
            s.messages = vec![long("m1")];
            s.start_forward(0, tx);
            assert!(s.ask.is_none() && s.picking.is_some());
        });
        rt.frame(1.0 / 60.0);
        rt.click(&format!("chat/{ana}"));
        rt.frame(1.0 / 60.0);
        rt.update(|s, tx| {
            assert!(s.is_open(ana) && s.picking.is_none());
            assert!(s.forward.as_ref().is_some_and(|f| f.from == budi && f.id == "m1"));
            // It waits in its chat like any draft, and takes no files.
            s.add_files(&["/etc/hosts".into()], tx);
            assert!(s.attachments.is_empty());
            s.open_chat(budi.into(), "Budi".into(), false, tx);
            assert!(s.forward.is_none());
            s.open_chat(ana.into(), "Ana".into(), true, tx);
            assert!(s.forward.is_some());
            // The composer's own picker schedules it, with or without text.
            s.ask_schedule(tx);
            s.when.replace_text("2h");
            s.schedule_draft(tx);
            assert!(s.forward.is_none() && !s.scheduling);
            // Editing a scheduled one shows what it forwards; the rest edits as usual.
            s.scheduled = vec![Scheduled { id: "s1".into(), jid: ana.into(), forward: Some(long("m1")), text: "lama".into(), state: "waiting".into(), ..Default::default() }];
            s.sched_edit("s1", tx);
            assert!(s.forward.is_some() && s.draft.text == "lama");
            s.apply(Event::Scheduled { items: Vec::new() }, tx);
            assert!(s.forward.is_none() && s.draft.text == "lama", "the text outlives the schedule");
        });
    }

    /// An app in the Simple style with two chats, the first open on a message with a link.
    fn simple_app() -> rune::Runtime<State> {
        let mut rt = app();
        rt.update(|s, tx| {
            let chat = |jid: &str, name: &str| Chat { jid: jid.into(), name: name.into(), ..Default::default() };
            s.chats = vec![chat("1@s.whatsapp.net", "Budi"), chat("2@s.whatsapp.net", "Ana")];
            s.choose_style(Style::Simple, tx);
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), false, tx);
            s.messages = vec![Msg { id: "m1".into(), ts: 1_765_850_000, text: "cek https://a.id ya".into(), ..Default::default() }];
        });
        rt.frame(1.0 / 60.0);
        rt
    }

    /// Presses a key as the window hears it. Whether the app took it.
    fn press(rt: &mut rune::Runtime<State>, key: rune::Key) -> bool {
        let mut took = false;
        rt.update(|s, tx| took = keys::capture(s, &rune::KeyEvent { key, mods: rune::Mods::NONE }, tx));
        rt.frame(1.0 / 60.0);
        took
    }

    #[test]
    fn simple_letters_go_to_the_message_not_to_commands() {
        let mut rt = simple_app();
        rt.update(|_, tx| assert_eq!(tx.focused(), Some("composer"), "an open chat is ready to type in"));
        rt.update(|s, tx| {
            s.pane = Pane::List;
            tx.blur();
        });
        rt.frame(1.0 / 60.0);
        // In Vim, `s` in the list archives the chat under the cursor.
        assert!(press(&mut rt, rune::Key::Text("s".into())));
        rt.update(|s, tx| {
            assert_eq!(s.draft.text, "s");
            assert!(s.toast.is_none() && s.ask.is_none());
            assert_eq!(tx.focused(), Some("composer"));
        });
        assert!(!press(&mut rt, rune::Key::Text("i".into())), "the focused field types by itself");
        // Escape drops the reply first, then closes the chat and keeps its draft.
        rt.update(|s, tx| s.start_reply(0, tx));
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(s.reply.is_none() && s.open.is_some()));
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(s.open.is_none() && s.drafts.contains_key("1@s.whatsapp.net")));
        // With no chat open, typing searches and Enter opens the result.
        press(&mut rt, rune::Key::Text("a".into()));
        rt.update(|s, _| s.search.replace_text("ana"));
        press(&mut rt, rune::Key::Enter);
        rt.update(|s, _| assert!(s.is_open("2@s.whatsapp.net")));
    }

    #[test]
    fn simple_menu_buttons_open_the_menus() {
        let mut rt = simple_app();
        rt.click("msg-menu/m1");
        assert!(rt.popup_menu().is_some());
        rt.resolve_popup(Some("reply")).unwrap();
        rt.frame(1.0 / 60.0);
        rt.update(|s, tx| {
            assert_eq!(s.reply.as_deref(), Some("m1"));
            assert_eq!(tx.focused(), Some("composer"));
        });
        // The chat's button opens its menu without opening the chat.
        rt.click("chat-menu/2@s.whatsapp.net");
        assert!(rt.popup_menu().is_some());
        rt.resolve_popup(None).unwrap();
        rt.update(|s, _| assert!(s.is_open("1@s.whatsapp.net")));
        rt.click("chat-menu/1@s.whatsapp.net");
        rt.resolve_popup(Some("close")).unwrap();
        rt.update(|s, _| assert!(s.open.is_none()));
    }

    #[test]
    fn themes_are_found_added_used_and_removed() {
        let dir = std::env::temp_dir().join(format!("keely-themes-{}", std::process::id()));
        let file = dir.join("settings.json");
        let theme = |id: &str, bg: &str| vscode::Theme { id: id.into(), name: id.into(), dark: true, colors: [("editor.background".to_owned(), bg.to_owned())].into() };
        let mut rt = simple_app();
        rt.update(|s, _| s.settings = Some(file.clone()));
        rt.click("themes");
        rt.frame(1.0 / 60.0);
        rt.update(|s, tx| {
            s.themes.query.replace_text("night");
            s.themes_enter(tx);
            let found = themes::Found { id: "a.night".into(), name: "Night".into(), publisher: "a".into() };
            s.apply(Event::ThemeResults { query: "night".into(), items: vec![found] }, tx);
        });
        rt.frame(1.0 / 60.0);
        rt.click("theme-found/a.night");
        // A lone theme is used at once. Of several, the user picks.
        rt.update(|s, tx| {
            s.apply(Event::ThemesAdded { themes: vec![theme("a.night/Night", "#101020")] }, tx);
            assert_eq!(s.themes.active.as_deref(), Some("a.night/Night"));
            s.apply(Event::ThemesAdded { themes: vec![theme("b.day/One", "#fff"), theme("b.day/Two", "#000")] }, tx);
            assert_eq!(s.themes.active.as_deref(), Some("a.night/Night"));
        });
        rt.frame(1.0 / 60.0);
        rt.click("theme/b.day/One");
        rt.update(|s, _| assert!(s.themes.palette().is_some_and(|p| !p.dark)));
        // It all comes back after a restart.
        let mut again = app();
        again.update(|s, tx| {
            s.settings = Some(file.clone());
            s.load_themes(settings::load(&file).theme, tx);
            assert_eq!((s.themes.active.as_deref(), s.themes.len()), (Some("b.day/One"), 5));
        });
        // Removing the one in use gives the app's own colours back, and Escape the chats.
        rt.frame(1.0 / 60.0);
        rt.click("theme/b.day/One/remove");
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| {
            assert!(s.themes.active.is_none() && s.themes.palette().is_none() && s.themes.len() == 4);
            assert!(!s.themes.open && s.is_open("1@s.whatsapp.net"));
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vim_keys_work_in_the_theme_list() {
        let mut rt = app();
        let key = |c: &str| rune::Key::Text(c.into());
        rt.update(|s, tx| {
            s.chats = vec![Chat { jid: "1@s.whatsapp.net".into(), name: "Budi".into(), ..Default::default() }];
            s.apply(Event::ThemesAdded { themes: vec![vscode::Theme { id: "a.b/C".into(), ..Default::default() }] }, tx);
            s.themes.active = None;
        });
        press(&mut rt, key(" "));
        press(&mut rt, key("c"));
        press(&mut rt, key("j"));
        press(&mut rt, key("l"));
        rt.update(|s, _| assert!(s.themes.open && s.open.is_none() && s.themes.active.as_deref() == Some("a.b/C")));
        // `s` archives a chat in the chat list. Here it must not reach the hidden one.
        press(&mut rt, key("s"));
        rt.update(|s, _| assert!(s.toast.is_none()));
        press(&mut rt, key("x"));
        rt.update(|s, _| assert!(s.themes.active.is_none() && s.themes.len() == 2));
        press(&mut rt, key("/"));
        rt.update(|_, tx| assert_eq!(tx.focused(), Some("theme-search")));
        press(&mut rt, rune::Key::Escape);
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(!s.themes.open));
    }

    #[test]
    fn a_link_in_a_message_opens_on_click() {
        let mut rt = simple_app();
        let (x, y) = rt.find("https://a.id").expect("the link is pressable");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.take_url_requests(), ["https://a.id"]);
    }

    #[test]
    fn the_style_switches_from_the_help_sheet() {
        let mut rt = simple_app();
        let shows = |rt: &rune::Runtime<State>, key: &str| rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key));
        assert!(shows(&rt, "msg-menu/m1") && !shows(&rt, "mode"));
        rt.click("help");
        rt.frame(1.0 / 60.0);
        rt.click("style/Vim");
        rt.update(|s, tx| {
            assert!(s.style == Style::Vim && s.help_view);
            s.toggle_help(tx);
        });
        rt.frame(1.0 / 60.0);
        assert!(!shows(&rt, "msg-menu/m1") && shows(&rt, "mode"));
        // The sensor button works in both styles.
        rt.click("sensor");
        rt.update(|s, _| assert!(s.sensor));
    }

    #[test]
    fn an_edit_outlives_its_cancelled_schedule() {
        let mut rt = app();
        rt.update(|s, tx| {
            s.scheduled = vec![Scheduled { id: "s1".into(), jid: "1@s.whatsapp.net".into(), text: "pagi".into(), state: "waiting".into(), ..Default::default() }];
            s.sched_edit("s1", tx);
            s.draft.replace_text("pagi bu, revisi panjang");
            s.apply(Event::Scheduled { items: Vec::new() }, tx);
            assert_eq!(s.draft.text, "pagi bu, revisi panjang");
            assert!(s.sched_edit.is_none() && !s.scheduling, "Enter would save to a message that is gone");
        });
    }

    /// A Vim-style app with two chats, the first open on two of your own messages.
    fn vim_app() -> rune::Runtime<State> {
        let mut rt = app();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        rt.update(|s, tx| {
            let chat = |jid: &str, name: &str| Chat { jid: jid.into(), name: name.into(), ..Default::default() };
            s.chats = vec![chat("1@s.whatsapp.net", "Budi"), chat("2@s.whatsapp.net", "Ana")];
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), false, tx);
            s.messages = vec![
                Msg { id: "m1".into(), ts: now - 60, text: "halo".into(), ..Default::default() },
                Msg { id: "m2".into(), ts: now - 30, text: "siap".into(), from_me: true, status: 2, ..Default::default() },
            ];
            s.normal(Pane::Chat, tx);
        });
        rt.frame(1.0 / 60.0);
        rt
    }

    fn key(c: &str) -> rune::Key {
        rune::Key::Text(c.into())
    }

    #[test]
    fn escape_never_drops_files_and_closes_the_chat_from_the_list() {
        let mut rt = vim_app();
        rt.update(|s, tx| {
            s.attachments = vec!["/etc/hosts".into()];
            s.start_reply(0, tx);
        });
        rt.frame(1.0 / 60.0);
        // Out of typing, the reply goes, then the list, where Escape closes the chat.
        for _ in 0..3 {
            press(&mut rt, rune::Key::Escape);
        }
        rt.update(|s, _| {
            assert!(s.reply.is_none(), "Escape drops a reply");
            assert_eq!(s.attachments.len(), 1, "Escape dropped the files");
            assert!(s.is_open("1@s.whatsapp.net") && s.pane == Pane::List);
        });
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, tx| {
            assert!(s.open.is_none(), "Escape in the list closes the chat");
            // Its files wait for it.
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), false, tx);
            assert_eq!(s.attachments.len(), 1);
        });
        // An edit that changed stays too; `Space d` drops it all.
        rt.update(|s, tx| {
            s.start_edit(1, tx);
            s.draft.replace_text("siap, tak cek");
        });
        rt.frame(1.0 / 60.0);
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, tx| {
            assert!(s.editing.is_some() && s.draft.text == "siap, tak cek");
            s.normal(Pane::Chat, tx);
        });
        press(&mut rt, key(" "));
        press(&mut rt, key("d"));
        rt.update(|s, _| assert!(s.editing.is_none() && s.attachments.is_empty() && s.draft.text.is_empty()));
    }

    #[test]
    fn plus_shows_the_reactions_above_the_message() {
        let mut rt = vim_app();
        rt.update(|s, _| s.msel = Some(1));
        rt.frame(1.0 / 60.0);
        let at = |rt: &rune::Runtime<State>, key: &str| rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect);
        let before = (at(&rt, "msg/m1"), at(&rt, "msg/m2"));
        press(&mut rt, key("+"));
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        let shows = |rt: &rune::Runtime<State>, key: &str| rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key));
        assert!(shows(&rt, "react-picker") && !shows(&rt, "which-key"), "the choices show in the chat, not the list");
        let picker = at(&rt, "react-picker").unwrap();
        let bubble = at(&rt, "msg/m2").unwrap();
        assert!(picker[1] + picker[3] <= bubble[1], "the picker sits above its message: {picker:?} {bubble:?}");
        assert_eq!((at(&rt, "msg/m1"), at(&rt, "msg/m2")), before, "the picker floats: no message moved");
        press(&mut rt, rune::Key::Escape);
        assert!(!shows(&rt, "react-picker"));
    }

    #[test]
    fn deleting_and_sending_now_wait_for_their_own_key() {
        let mut rt = vim_app();
        rt.update(|s, _| s.pane = Pane::List);
        // `dd` asks in line. Enter opens chats, so it must not be a yes.
        press(&mut rt, key("d"));
        press(&mut rt, key("d"));
        rt.update(|s, _| assert!(s.ask.as_ref().is_some_and(|a| a.what == ask::What::DeleteChat && !a.in_chat)));
        press(&mut rt, rune::Key::Enter);
        press(&mut rt, key("s"));
        rt.update(|s, _| assert!(s.ask.is_some() && s.toast.is_none(), "another key answered or acted"));
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(s.ask.is_none() && s.is_open("1@s.whatsapp.net")));
        // In the scheduled list `s` is "send now", and `s` archives one view away: it asks.
        rt.update(|s, _| {
            s.scheduled = vec![Scheduled { id: "s1".into(), jid: "2@s.whatsapp.net".into(), text: "pagi".into(), state: "waiting".into(), ..Default::default() }];
            s.toggle_sched_view();
        });
        press(&mut rt, key("s"));
        rt.update(|s, _| assert!(s.ask.as_ref().is_some_and(|a| a.what == ask::What::SendNow && a.id == "s1")));
        press(&mut rt, key("n"));
        press(&mut rt, key("x"));
        rt.update(|s, _| assert!(s.ask.as_ref().is_some_and(|a| a.what == ask::What::DeleteSched)));
        press(&mut rt, key("y"));
        rt.update(|s, _| assert!(s.ask.is_none() && s.toast.as_ref().is_some_and(|(t, _)| t == "Schedule deleted")));
        // A message asks above the composer, and only for whom it can still be deleted.
        rt.update(|s, tx| {
            s.toggle_sched_view();
            s.normal(Pane::Chat, tx);
            s.msel = Some(0);
        });
        press(&mut rt, key("d"));
        press(&mut rt, key("d"));
        rt.update(|s, _| assert!(s.ask.as_ref().is_some_and(|a| a.in_chat && a.what == ask::What::DeleteMsg { everyone: false })));
        press(&mut rt, key("e"));
        rt.update(|s, _| assert!(s.ask.is_some(), "someone else's message can't be deleted for everyone"));
        press(&mut rt, key("m"));
        rt.update(|s, _| assert!(s.ask.is_none()));
    }

    #[test]
    fn a_search_ends_when_its_chat_opens() {
        let mut rt = vim_app();
        press(&mut rt, key("/"));
        rt.update(|s, _| s.search.replace_text("ana"));
        rt.frame(1.0 / 60.0);
        press(&mut rt, rune::Key::Enter);
        rt.update(|s, _| {
            assert!(s.is_open("2@s.whatsapp.net") && s.search.text.is_empty());
            assert_eq!(s.visible().len(), 2, "the list stayed filtered");
            assert_eq!(s.cursor, 1);
            assert_eq!(s.last_chat.as_deref(), Some("1@s.whatsapp.net"));
        });
        // Back to the chat before, and Escape in a search empties it.
        press(&mut rt, rune::Key::Escape);
        press(&mut rt, key(" "));
        press(&mut rt, key(" "));
        rt.update(|s, _| assert!(s.is_open("1@s.whatsapp.net")));
        press(&mut rt, key("/"));
        rt.update(|s, _| s.search.replace_text("zzz"));
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(s.search.text.is_empty() && s.cursor == 0));
        // A number no chat matches starts a new chat instead of a dialog.
        rt.update(|s, _| s.search.replace_text("+62 812 5550 142"));
        rt.update(|s, tx| {
            assert_eq!(s.new_number().as_deref(), Some("+628125550142"));
            s.start_new_chat(tx);
            assert!(s.checking);
        });
    }

    #[test]
    fn up_edits_the_last_message() {
        let mut rt = vim_app();
        press(&mut rt, key("i"));
        rt.update(|_, tx| assert_eq!(tx.focused(), Some("composer")));
        assert!(press(&mut rt, rune::Key::Up));
        rt.update(|s, _| assert!(s.editing.as_deref() == Some("m2") && s.draft.text == "siap"));
        // Unchanged, Escape leaves the edit; the caret stays free with text typed.
        press(&mut rt, rune::Key::Escape);
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, tx| {
            assert!(s.editing.is_none() && s.draft.text.is_empty());
            s.insert_composer(tx);
            s.draft.replace_text("x");
        });
        rt.frame(1.0 / 60.0);
        assert!(!press(&mut rt, rune::Key::Up), "Up moves the caret once there is text");
    }

    #[test]
    fn chats_are_organised_in_keely_alone() {
        let mut rt = vim_app();
        let ana = "2@s.whatsapp.net";
        rt.update(|s, _| {
            s.chats[1].needs_reply = true;
            s.chats[1].last_ts = 10;
            s.chats_rev += 1;
            s.pane = Pane::List;
        });
        // Tab goes through the filters; Reply shows who waits.
        press(&mut rt, rune::Key::Tab);
        rt.update(|s, _| assert!(s.filter == local::Filter::Unread && s.visible().is_empty()));
        press(&mut rt, rune::Key::Tab);
        rt.update(|s, _| assert_eq!(s.cursor_chat().map(|(j, _)| j).as_deref(), Some(ana)));
        // Handled: it leaves the filter without a word to WhatsApp.
        press(&mut rt, key(" "));
        press(&mut rt, key("h"));
        rt.update(|s, _| assert!(s.visible().is_empty() && s.local.handled.contains_key(ana)));
        rt.update(|s, _| {
            s.set_filter(local::Filter::All);
            s.cursor = 1;
        });
        press(&mut rt, key(" "));
        press(&mut rt, key("m"));
        rt.update(|s, _| assert!(s.local.muted(ana)));
        // `Space z` waits for when; the reminder brings the chat back to Reply later.
        press(&mut rt, key(" "));
        press(&mut rt, key("z"));
        rt.update(|s, _| assert_eq!(s.pending, "z"));
        press(&mut rt, key("1"));
        rt.update(|s, _| {
            let at = s.local.snoozed[ana];
            assert!(at > organize::now() + 3500 && s.pending.is_empty());
            assert!(s.local.waiting(&s.chats[1], at) && !s.local.waiting(&s.chats[1], at - 1));
        });
        // A saved reply: "/+word text" saves it, "/word" offers it.
        rt.update(|s, tx| {
            s.open_chat("1@s.whatsapp.net".into(), "Budi".into(), true, tx);
            s.draft.replace_text("/+pagi pagi mas, izin update");
            s.send_draft(tx);
            assert!(s.draft.text.is_empty() && s.local.snippets["pagi"] == "pagi mas, izin update");
            s.draft.replace_text("/pa");
        });
        rt.frame(1.0 / 60.0);
        assert!(press(&mut rt, rune::Key::Tab));
        rt.update(|s, _| assert_eq!(s.draft.text, "pagi mas, izin update"));
    }

    #[test]
    fn a_search_finds_messages_and_contacts_and_jumps_far_back() {
        let mut rt = vim_app();
        let ana = "2@s.whatsapp.net";
        let msg = |id: &str, ts: i64| Msg { id: id.into(), ts, text: format!("pesan {id}"), ..Default::default() };
        press(&mut rt, key("/"));
        rt.update(|s, tx| {
            s.search.replace_text("invoice");
            s.search_changed(tx);
            s.apply(Event::Contacts { items: vec![Member { jid: "9@s.whatsapp.net".into(), name: "Invoice Desk".into() }] }, tx);
            s.apply(Event::Found { query: "old text".into(), items: vec![Hit { jid: ana.into(), name: "Ana".into(), msg: msg("x", 1) }] }, tx);
            assert!(s.hits.is_empty(), "results for another text were shown");
            s.apply(Event::Found { query: "invoice".into(), items: vec![Hit { jid: ana.into(), name: "Ana".into(), msg: msg("old", 50) }] }, tx);
            // No chat is named "invoice": the list is the contact, then the message.
            assert_eq!(&s.extras()[..], &[find::Extra::Contact(0), find::Extra::Hit(0)]);
            assert_eq!(s.list_len(), 2);
        });
        rt.frame(1.0 / 60.0);
        // Down to the message, Enter opens its chat and asks for the messages around it.
        press(&mut rt, rune::Key::Down);
        press(&mut rt, rune::Key::Enter);
        rt.update(|s, tx| {
            assert!(s.is_open(ana) && s.search.text.is_empty());
            let around = vec![msg("older", 40), msg("old", 50), msg("newer", 60)];
            s.apply(Event::Around { jid: ana.into(), id: "old".into(), messages: around, newer: true }, tx);
            assert_eq!((s.msel, s.detached), (Some(1), true));
            // A message that arrives now is counted, not appended to the old ones.
            s.apply(Event::Msg { jid: ana.into(), msg: msg("fresh", 999), new: true, mention: false }, tx);
            assert_eq!((s.messages.len(), s.below), (3, 1));
            // The page before what's loaded goes on top, and the selection stays on its message.
            s.load_older();
            assert_eq!(s.older, find::Older::Loading);
            s.apply(Event::Older { jid: ana.into(), messages: vec![msg("first", 10), msg("older", 40)], more: false }, tx);
            assert_eq!(s.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["first", "older", "old", "newer"]);
            assert_eq!((s.msel, s.older), (Some(2), find::Older::End));
            // The chat's recent messages bring it back to its end.
            s.apply(Event::History { jid: ana.into(), messages: vec![msg("newer", 60), msg("fresh", 999)] }, tx);
            assert!(!s.detached && s.older == find::Older::Idle);
        });
    }

    #[test]
    fn a_click_selects_a_message_and_still_opens_its_link() {
        let mut rt = vim_app();
        rt.update(|s, _| {
            s.messages[0].text = "cek https://a.id ya".into();
            s.msel = Some(1);
        });
        rt.frame(1.0 / 60.0);
        let (x, y) = rt.find("https://a.id").expect("the link is pressable");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.take_url_requests(), ["https://a.id"]);
        // Beside the link, the press picks the message for the keys.
        rt.click("msg/m1");
        rt.update(|s, _| assert_eq!(s.msel, Some(0)));
    }

    #[test]
    fn a_peek_leaves_the_chat_unread_until_you_type() {
        let mut rt = vim_app();
        let ana = "2@s.whatsapp.net";
        rt.update(|s, _| {
            s.chats[1].unread = 2;
            s.chats_rev += 1;
            s.pane = Pane::List;
            s.cursor = 1;
        });
        press(&mut rt, key("L"));
        rt.update(|s, tx| {
            assert!(s.is_open(ana) && s.peeking);
            assert_eq!(s.chats[1].unread, 2, "a peek read the chat");
            // The list comes again from the bridge: still unread, and the line shows where.
            let msgs = vec![Msg { id: "a".into(), ts: 1, ..Default::default() }, Msg { id: "b".into(), ts: 2, ..Default::default() }, Msg { id: "c".into(), ts: 3, ..Default::default() }];
            s.apply(Event::History { jid: ana.into(), messages: msgs }, tx);
            let chats = s.chats.clone();
            s.apply(Event::Chats { chats }, tx);
            assert_eq!(s.chats[1].unread, 2);
            assert_eq!(s.unread_mark, Some(("b".into(), 2)));
        });
        // Typing in it reads it.
        press(&mut rt, key("i"));
        rt.update(|s, _| assert!(!s.peeking && s.chats[1].unread == 0));
    }

    #[test]
    fn a_double_enter_sends_the_waiting_message_now() {
        let mut rt = vim_app();
        rt.update(|s, tx| {
            s.insert_composer(tx);
            s.draft.replace_text("halo");
        });
        rt.frame(1.0 / 60.0);
        let enter = || rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::NONE };
        rt.key(enter());
        rt.frame(1.0 / 60.0);
        rt.update(|s, _| assert!(s.held.is_some() && s.draft.text.is_empty()));
        rt.key(enter());
        rt.frame(1.0 / 60.0);
        rt.update(|s, _| assert!(s.held.is_none() && s.local.outbox.is_empty()));
    }

    #[test]
    fn a_sent_message_can_be_taken_back() {
        let mut rt = vim_app();
        rt.update(|s, tx| {
            s.insert_composer(tx);
            s.draft.replace_text("halo");
            s.send_draft(tx);
            // It waits, and is on disk in case the app closes meanwhile.
            assert!(s.held.is_some() && s.local.outbox.len() == 1 && s.draft.text.is_empty());
            // While it waits, frames keep coming so its bar runs down.
            assert!(s.tick_held(tx) && s.held.is_some());
            assert!(s.undo_send(tx));
            assert!(s.draft.text == "halo" && s.held.is_none() && s.local.outbox.is_empty());
            // The next send lets the one before it go first.
            s.send_draft(tx);
            s.draft.replace_text("lagi");
            s.send_draft(tx);
            assert_eq!(s.held.as_ref().map(|(h, _)| h.text.as_str()), Some("lagi"));
            // A single Enter later on does nothing; a double Enter sends it now.
            s.last_enter = s.last_enter.map(|t| t - organize::DOUBLE_ENTER);
            s.send_draft(tx);
            assert!(s.held.is_some());
            s.send_draft(tx);
            assert!(s.held.is_none() && s.local.outbox.is_empty());
            // Turned off, a message goes at once.
            s.draft.replace_text("/undo off");
            s.send_draft(tx);
            s.draft.replace_text("halo");
            s.send_draft(tx);
            assert!(s.local.no_undo && s.held.is_none());
        });
        // One still held when the app closed comes back as a draft, not as a late message.
        let dir = std::env::temp_dir().join(format!("keely-held-{}", std::process::id()));
        let path = dir.join("local.json");
        let mut left = local::Local::default();
        left.outbox = vec![local::Held { jid: "2@s.whatsapp.net".into(), text: "belum terkirim".into(), ..Default::default() }];
        local::save(&path, &left).unwrap();
        let mut again = app();
        again.update(|s, tx| {
            s.load_local(path.clone(), tx);
            assert!(s.local.outbox.is_empty() && s.held.is_none());
            assert_eq!(s.drafts["2@s.whatsapp.net"].text, "belum terkirim");
        });
        assert!(local::load(&path).outbox.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mention_marks_its_chat_until_it_is_opened() {
        let mut rt = vim_app();
        let ana = "2@s.whatsapp.net";
        rt.update(|s, tx| {
            s.local.toggle_mute(ana);
            let msg = Msg { id: "x".into(), text: "@Benny cek ya".into(), ..Default::default() };
            s.apply(Event::Msg { jid: ana.into(), msg: msg.clone(), new: true, mention: false }, tx);
            assert!(s.local.mentioned.is_empty());
            s.apply(Event::Msg { jid: ana.into(), msg, new: true, mention: true }, tx);
            assert!(s.local.mentioned.contains(ana));
            s.set_filter(local::Filter::Mentions);
            assert_eq!(s.cursor_chat().map(|(j, _)| j).as_deref(), Some(ana));
            s.open_chat(ana.into(), "Ana".into(), false, tx);
            assert!(s.local.mentioned.is_empty());
        });
    }

    #[test]
    fn several_messages_are_picked_and_one_is_saved() {
        let mut rt = vim_app();
        let pick_both = |rt: &mut rune::Runtime<State>| {
            for i in 0..2 {
                rt.update(|s, _| s.msel = Some(i));
                press(rt, key("v"));
            }
        };
        pick_both(&mut rt);
        rt.update(|s, _| assert_eq!(s.marks.len(), 2));
        // `f` forwards them together, in their order.
        press(&mut rt, key("f"));
        rt.update(|s, _| {
            let f = s.picking.as_ref().expect("a forward waits for its chat");
            assert_eq!((f.id.as_str(), f.more.as_slice(), f.line.as_str()), ("m1", &["m2".to_owned()][..], "2 messages"));
            assert!(s.marks.is_empty());
        });
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, tx| s.normal(Pane::Chat, tx));
        // `dd` asks once for all of them, under the last, and only for this account.
        pick_both(&mut rt);
        press(&mut rt, key("d"));
        press(&mut rt, key("d"));
        rt.update(|s, _| {
            let a = s.ask.as_ref().expect("it asks");
            assert_eq!((a.id.as_str(), a.more.as_slice(), &a.what), ("m2", &["m1".to_owned()][..], &ask::What::DeleteMsg { everyone: false }));
        });
        press(&mut rt, rune::Key::Escape);
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(s.ask.is_none() && s.marks.is_empty(), "Escape lets go of the picks"));
        // `Space b` saves the message; the saved list opens its chat at it.
        rt.update(|s, _| s.msel = Some(0));
        press(&mut rt, key(" "));
        press(&mut rt, key("b"));
        rt.update(|s, _| assert!(s.local.is_saved("1@s.whatsapp.net", "m1")));
        // `Space z` in a chat is a reminder for the message, which saves it too.
        rt.update(|s, _| s.msel = Some(1));
        press(&mut rt, key(" "));
        press(&mut rt, key("z"));
        press(&mut rt, key("1"));
        rt.update(|s, _| assert!(s.local.saved[0].id == "m2" && s.local.saved[0].remind.is_some() && s.local.snoozed.is_empty()));
        press(&mut rt, key(" "));
        press(&mut rt, key("B"));
        rt.update(|s, _| assert!(s.shelf == Some(shelf::Shelf::Saved) && s.shelf_len() == 2 && s.pane == Pane::List));
        press(&mut rt, key("j"));
        press(&mut rt, key("x"));
        rt.update(|s, _| assert!(s.local.saved.len() == 1 && s.local.saved[0].id == "m2"));
        press(&mut rt, rune::Key::Enter);
        rt.update(|s, _| assert_eq!(s.msel, Some(1)));
        // A gallery asks the bridge for its part; Tab moves to the next one.
        press(&mut rt, key(" "));
        press(&mut rt, key("g"));
        rt.update(|s, tx| {
            let photo = Msg { id: "p".into(), kind: "image".into(), ..Default::default() };
            s.apply(Event::Gallery { jid: "1@s.whatsapp.net".into(), part: "docs".into(), items: vec![photo.clone()] }, tx);
            assert!(s.gallery.is_empty(), "another part's answer was shown");
            s.apply(Event::Gallery { jid: "1@s.whatsapp.net".into(), part: "media".into(), items: vec![photo] }, tx);
            assert_eq!(s.shelf_len(), 1);
        });
        press(&mut rt, rune::Key::Tab);
        rt.update(|s, _| assert!(matches!(&s.shelf, Some(shelf::Shelf::Gallery { part: shelf::Part::Docs, .. })) && s.gallery.is_empty()));
        press(&mut rt, rune::Key::Escape);
        rt.update(|s, _| assert!(s.shelf.is_none()));
    }

    #[test]
    fn a_search_that_matches_chats_and_finds_more_shows_both() {
        // Once crashed: the chat list lost its growth when rows followed it.
        let mut rt = vim_app();
        press(&mut rt, key("/"));
        rt.update(|s, tx| {
            s.search.replace_text("an");
            s.search_changed(tx);
            s.apply(Event::Contacts { items: vec![Member { jid: "9@s.whatsapp.net".into(), name: "Anton".into() }] }, tx);
            s.apply(Event::Found { query: "an".into(), items: vec![Hit { jid: "1@s.whatsapp.net".into(), name: "Budi".into(), msg: Msg { id: "m1".into(), ts: 1, text: "makan".into(), ..Default::default() } }] }, tx);
            assert_eq!((s.visible().len(), s.extras().len()), (1, 2));
        });
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("contact/9@s.whatsapp.net")), "the contact row shows");
        // The last row is the message; Enter opens its chat.
        press(&mut rt, rune::Key::Down);
        press(&mut rt, rune::Key::Down);
        press(&mut rt, rune::Key::Enter);
        rt.update(|s, _| assert!(s.is_open("1@s.whatsapp.net") && s.search.text.is_empty()));
    }

    #[test]
    fn an_agent_keeps_a_reminder_through_the_bridge() {
        let mut rt = vim_app();
        // As the bridge writes it (agentlocal.go).
        let line = r#"{"t":"local","op":"remind","jid":"2@s.whatsapp.net","name":"Ana","id":"m9","line":"cek invoice","ts":5,"at":4102444800,"req":"7"}"#;
        let ev: Event = serde_json::from_str(line).expect("the bridge's event reads");
        rt.update(|s, tx| {
            s.apply(ev, tx);
            let m = &s.local.saved[0];
            assert_eq!((m.jid.as_str(), m.id.as_str(), m.line.as_str(), m.remind), ("2@s.whatsapp.net", "m9", "cek invoice", Some(4_102_444_800)));
        });
        // The answer goes back as the bridge reads it.
        let done = serde_json::to_value(Command::LocalDone { id: "7".into(), error: String::new() }).unwrap();
        assert_eq!(done, serde_json::json!({"c": "local_done", "id": "7", "error": ""}));
    }

    #[test]
    fn small_motions_show_and_then_stop() {
        let mut rt = vim_app();
        // A copy flashes its message instead of a toast, then the frames stop.
        rt.update(|s, tx| {
            s.msel = Some(0);
            s.copy_text(tx);
            assert!(s.toast.is_none() && s.flash_of("m1") > 0.9);
            assert!(s.moving().flash);
        });
        std::thread::sleep(motion::FLASH_FOR);
        rt.update(|s, tx| {
            assert!(!s.moving().any());
            assert!(s.tick_motion(tx), "one more frame draws it at rest");
            assert!(!s.tick_motion(tx), "then none");
        });
        // A deleted message leaves with a fade, not at once.
        rt.update(|s, tx| s.apply(Event::Deleted { jid: "1@s.whatsapp.net".into(), id: "m1".into() }, tx));
        rt.frame(1.0 / 60.0);
        assert!(rt.elements().iter().any(|e| e.exiting && e.key.as_deref() == Some("msg/m1")), "the bubble fades out");
    }

    #[test]
    fn only_pictures_near_the_view_are_decoded() {
        let mut rt = vim_app();
        rt.update(|s, _| {
            s.chats = (0..3000).map(|i| Chat { jid: format!("{i}@s.whatsapp.net"), avatar: format!("/a/{i}.jpg"), ..Default::default() }).collect();
            s.chats_rev += 1;
            s.open = Some(Open { jid: "2999@s.whatsapp.net".into(), name: String::new() });
            s.list_range = 100..115;
            let wanted = s.wanted_avatars();
            assert!(wanted.contains("/a/100.jpg") && wanted.contains("/a/2999.jpg"), "the rows in view and the open chat");
            assert!(wanted.len() <= 15 + 2 * AVATAR_MARGIN + 1, "{} pictures for 15 rows", wanted.len());
            assert!(!wanted.contains("/a/0.jpg"));
        });
    }

    #[test]
    fn a_group_shows_the_faces_of_who_wrote() {
        let mut rt = vim_app();
        rt.update(|s, tx| {
            s.open = Some(Open { jid: "g@g.us".into(), name: String::new() });
            s.messages = vec![Msg { id: "m1".into(), sender: "1@lid".into(), ..Default::default() }];
            s.apply(Event::Faces { items: [("1@lid".to_string(), "/f/1.jpg".to_string())].into() }, tx);
            assert!(s.wanted_avatars().contains("/f/1.jpg"));
            // A removed picture is forgotten.
            s.apply(Event::Faces { items: [("1@lid".to_string(), String::new())].into() }, tx);
            assert!(!s.wanted_avatars().contains("/f/1.jpg") && s.faces.is_empty());
        });
    }

    #[test]
    fn only_photos_near_the_view_are_downloaded() {
        let mut rt = vim_app();
        rt.update(|s, _| {
            s.messages = (0..100).map(|i| Msg { id: format!("p{i}"), kind: "image".into(), ts: i, ..Default::default() }).collect();
            s.msg_range = 90..100;
            s.fetch_asked.clear();
            s.sync_images();
            let asked: std::collections::BTreeSet<usize> = s.fetch_asked.iter().map(|id| id[1..].parse().unwrap()).collect();
            assert_eq!((asked.first(), asked.last()), (Some(&82), Some(&99)), "only those around the view");
            // Each once, however often the view moves over it.
            s.sync_images();
            assert_eq!(s.fetch_asked.len(), 18);
        });
    }

    #[test]
    fn a_long_message_opens_at_its_end() {
        let mut rt = app();
        rt.frame(1.0 / 60.0);
        for jid in ["1@s.whatsapp.net", "2@s.whatsapp.net", "1@s.whatsapp.net"] {
            open_long(&mut rt, jid);
            let opened = edges(&rt, jid).1;
            for _ in 0..600 {
                rt.frame(1.0 / 60.0);
            }
            let rest = edges(&rt, jid).1;
            assert!((opened - rest).abs() < 1.0 && rest < 720.0, "{jid} opened with its end at {opened}, then moved to {rest}");
        }
        // A long message that arrives while the chat is open glides in, not for seconds.
        rt.update(|s, tx| s.apply(Event::Msg { jid: "1@s.whatsapp.net".into(), msg: long("new"), new: true, mention: false }, tx));
        for _ in 0..120 {
            rt.frame(1.0 / 60.0);
        }
        let soon = edges(&rt, "new").0;
        for _ in 0..600 {
            rt.frame(1.0 / 60.0);
        }
        assert!((soon - edges(&rt, "new").0).abs() < 50.0, "a new long message was still growing after two seconds");
    }
}

fn poll(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    s.sync_images();
    s.sync_thumbs();
    let mut changed = s.finish_copy(tx);
    changed |= s.check_reminders(tx);
    changed |= s.tick_voice(tx);
    changed |= s.tick_search();
    changed |= s.tick_held(tx);
    changed |= s.tick_link(tx);
    changed |= s.tick_motion(tx);
    let ready = s.imgs.values().chain(s.avatars.values()).filter(|i| i.is_ready()).count()
        + s.thumbs.values().filter(|t| t.image().is_some()).count()
        + s.viewer.as_ref().and_then(|v| v.image.as_ref()).is_some_and(Image::is_ready) as usize
        + s.link_img_ready() as usize;
    if ready != s.ready {
        s.ready = ready;
        changed = true;
    }
    let typing = s.typing.len();
    s.typing.retain(|_, (_, until)| Instant::now() < *until);
    changed |= s.typing.len() != typing;
    if let Some((_, until)) = &s.toast
        && Instant::now() >= *until
    {
        s.toast = None;
        changed = true;
    }
    changed
}

fn start_bridge(handle: AppHandle<State>) {
    let events = handle.clone();
    let spawned = bridge::spawn(move |ev| match ev {
        Some(ev) => events.update(move |s, tx| s.apply(ev, tx)),
        None => events.update(|s, _| {
            s.conn = Conn::Down;
            s.bridge = None;
            s.themes_stopped();
        }),
    });
    handle.update(move |s, tx| match spawned {
        Ok(b) => {
            b.send(Command::Focus { on: s.focused });
            s.bridge = Some(b);
        }
        Err(e) => {
            s.conn = Conn::Down;
            s.notify(format!("The WhatsApp bridge failed to start: {e}"), tx);
        }
    });
}

/// Where pasted pictures wait in the composer. Sending or scheduling copies them, and the
/// composer starts empty, so the folder is emptied at each start.
fn pasted_dir() -> std::path::PathBuf {
    bridge::data_dir().join("pasted")
}

/// Saves a pasted picture as "Pasted image 2026-12-15 at 14.05.09.png".
fn save_pasted(png: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let dir = pasted_dir();
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S").to_string();
    let mut path = dir.join(format!("Pasted image {stamp}.png"));
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("Pasted image {stamp} ({n}).png"));
    }
    std::fs::write(&path, png)?;
    Ok(path)
}

/// A panic aborts the app, and an installed app's stderr goes nowhere: keep the last one on disk.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let dir = bridge::data_dir();
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("crash.log"), format!("{at}\n{info}\n")));
        default(info);
    }));
}

fn main() {
    log_panics();
    let _ = std::fs::remove_dir_all(pasted_dir());
    rune::prewarm_gpu();
    let spec = AppSpec {
        poll: Some(poll),
        setup: Some(|s: &mut State, waker| {
            s.cache = Some(ImageCache::new(waker.clone()));
            s.waker = Some(waker);
        }),
        scenes: scenes::SCENES,
        min_size: Some((760.0, 520.0)),
        ..AppSpec::new("Keely", (1080.0, 720.0), State::default, ui::view)
    };
    // A chat rarely animates: two drawables instead of three save a full-window buffer (about
    // 40 MB on a large Retina window).
    let app = App::new(spec)
        .frame_latency(1)
        .titlebar(Titlebar::new(ui::BAR))
        .on_key_capture(keys::capture)
        .on_focus(|s: &mut State, on, _| s.set_focused(on));
    let handle = app.handle();
    notify::install(handle.clone());
    app.on_ready(move |_| {
        handle.update(|s, tx| {
            let path = bridge::data_dir().join("settings.json");
            let saved = settings::load(&path);
            s.settings = Some(path);
            s.style = saved.style;
            s.load_themes(saved.theme, tx);
            s.load_local(bridge::data_dir().join("local.json"), tx);
        });
        start_bridge(handle.clone());
    })
    .run();
}

#[cfg(test)]
mod bench {
    //! Time what a busy account costs: `cargo test --release bench -- --ignored --nocapture`.
    use super::*;
    use std::time::Instant;

    fn busy() -> rune::Runtime<State> {
        let mut rt = rune::Runtime::new(State { conn: Conn::Ready, linked: true, ..State::default() }, ui::view, (1400.0, 900.0), rune::Env::new(true, 1.0));
        rt.update(|s, tx| {
            let t = organize::now();
            s.chats = (0..3000).map(|i| Chat {
                jid: if i % 5 == 0 { format!("1203630{i:08}@g.us") } else { format!("6281{i:08}@s.whatsapp.net") },
                name: format!("Contact {i}"), last_ts: t - i * 60, last_text: "a last message long enough to be cut off in the list?".into(),
                unread: (i % 7 == 0) as u32, needs_reply: i % 3 == 0, ..Default::default()
            }).collect();
            s.chats_rev += 1;
            s.contacts = (0..6000).map(|i| Member { jid: format!("6289{i:08}@s.whatsapp.net"), name: format!("Person {i}") }).collect();
            for i in 0..200 {
                s.local.snooze(&format!("6281{:08}@s.whatsapp.net", i * 3 + 1), t + i * 600);
                s.local.toggle_mute(&format!("1203630{:08}@g.us", i * 5));
            }
            s.local.saved = (0..300).map(|i| local::Saved { jid: "x".into(), id: format!("s{i}"), line: "kept".into(), remind: (i % 2 == 0).then_some(t + i * 60), ..Default::default() }).collect();
            s.local_rev += 1;
            s.open_chat("628100000001@s.whatsapp.net".into(), "Contact 1".into(), false, tx);
            s.messages = (0..500).map(|i| Msg { id: format!("m{i}"), ts: t - (500 - i) * 90, from_me: i % 3 == 0, status: 3,
                text: format!("message {i} with *bold* and a link https://a.id/{i} and enough text to wrap onto the next line"),
                reactions: if i % 10 == 0 { vec![bridge::Reaction { emoji: "👍".into(), n: 2, mine: false }] } else { Vec::new() }, ..Default::default() }).collect();
            s.normal(Pane::Chat, tx);
        });
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn time(label: &str, n: usize, mut step: impl FnMut()) {
        let at = Instant::now();
        for _ in 0..n {
            step();
        }
        println!("{label:<34} {:>8.2} ms each", at.elapsed().as_secs_f64() * 1000.0 / n as f64);
    }

    #[test]
    #[ignore]
    fn bench_a_busy_account() {
        let mut rt = busy();
        let key = |c: &str| rune::KeyEvent { key: rune::Key::Text(c.into()), mods: rune::Mods::NONE };
        time("idle frame", 120, || { rt.frame(1.0 / 60.0); });
        time("j in the chat", 60, || {
            rt.update(|s, tx| { keys::capture(s, &key("k"), tx); });
            rt.frame(1.0 / 60.0);
        });
        rt.update(|s, tx| s.normal(Pane::List, tx));
        rt.update(|s, _| s.pane = Pane::List);
        time("j in the chat list", 60, || {
            rt.update(|s, tx| { keys::capture(s, &key("j"), tx); });
            rt.frame(1.0 / 60.0);
        });
        rt.update(|s, tx| s.insert_search(tx));
        let hits: Vec<Hit> = (0..60).map(|i| Hit { jid: format!("6281{i:08}@s.whatsapp.net"), name: format!("Contact {i}"), msg: Msg { id: format!("h{i}"), ts: i, text: "per".into(), ..Default::default() } }).collect();
        let mut q = String::from("pe");
        time("type in the search (with results)", 40, || {
            q.push('r');
            q.truncate(5);
            let (q2, hits) = (q.clone(), hits.clone());
            rt.update(move |s, tx| {
                s.search.replace_text(q2.clone());
                s.search_changed(tx);
                s.scene_hits(&q2, hits);
            });
            rt.frame(1.0 / 60.0);
        });
        time("Down in the search results", 40, || {
            rt.update(|s, _| s.cursor = (s.cursor + 1) % s.list_len().max(1));
            rt.frame(1.0 / 60.0);
        });
        rt.update(|s, _| { s.search.clear(); s.shelf = Some(shelf::Shelf::Reminders); });
        time("j in the reminders", 40, || {
            rt.update(|s, tx| { keys::capture(s, &key("j"), tx); });
            rt.frame(1.0 / 60.0);
        });
        rt.update(|s, tx| { s.close_shelf(); s.close_chat(tx); s.pane = Pane::Chat; });
        time("j in the overview", 40, || {
            rt.update(|s, tx| { keys::capture(s, &key("j"), tx); });
            rt.frame(1.0 / 60.0);
        });
    }
}
