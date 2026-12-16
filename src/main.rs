//! A keyboard-first WhatsApp client for one-to-one chats, built with Rune.

#![forbid(unsafe_code)]

mod actions;
mod attach;
mod bridge;
#[cfg(target_os = "macos")]
mod call;
mod cache;
mod fmt;
mod dialogs;
mod format;
mod icons;
mod keys;
mod login;
mod menus;
mod notify;
mod overview;
#[cfg(target_os = "macos")]
mod preview;
mod qr;
mod scenes;
mod settings;
mod simple;
mod composer;
mod schedule;
mod theme;
mod themes;
mod ui;
mod vscode;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bridge::{Bridge, Chat, Command, Event, Member, Msg, Scheduled};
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

pub enum Dialog {
    Help,
    NewChat,
    /// A destructive chat action waiting for a yes.
    Confirm(actions::Confirm),
    /// Delete message `idx`; `everyone` when it can still be deleted for everyone.
    DeleteMsg { idx: usize, everyone: bool },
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
    visible_cache: RefCell<Option<(u64, String, bool, Rc<[usize]>)>>,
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
    /// Photos of the open chat, by file path.
    pub imgs: HashMap<String, Image>,
    /// Chat pictures, by file path.
    pub avatars: HashMap<String, Image>,
    ready: usize,
    pub open: Option<Open>,
    pub messages: Vec<Msg>,
    /// Chats where someone is typing, with who (in a group) or "", until when it shows unless
    /// renewed: a lost "paused" must not leave it on.
    pub typing: HashMap<String, (String, Instant)>,
    pub draft: TextEdit,
    /// Unsent messages of the chats that aren't open.
    drafts: HashMap<String, composer::Composer>,
    pub dialog: Option<Dialog>,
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
    pub phone: TextEdit,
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
            msg_range: 0..0,
            avatars: HashMap::new(),
            ready: 0,
            open: None,
            messages: Vec::new(),
            typing: HashMap::new(),
            draft: TextEdit::default(),
            drafts: HashMap::new(),
            dialog: None,
            reply: None,
            forward: None,
            picking: None,
            attachments: Vec::new(),
            thumbs: HashMap::new(),
            downloading: std::collections::HashSet::new(),
            editing: None,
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
            phone: TextEdit::default(),
            checking: false,
            toast: None,
            focused: true,
            bridge: None,
        }
    }
}

const TOAST_FOR: Duration = Duration::from_secs(4);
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
        if let Some((rev, q, archived, v)) = &*self.visible_cache.borrow()
            && *rev == self.chats_rev
            && *archived == self.archived_view
            && *q == self.search.text
        {
            return v.clone();
        }
        let v: Rc<[usize]> = self.filter_chats().into();
        *self.visible_cache.borrow_mut() = Some((self.chats_rev, self.search.text.clone(), self.archived_view, v.clone()));
        v
    }

    fn filter_chats(&self) -> Vec<usize> {
        let q = self.search.text.trim().to_lowercase();
        let digits: String = q.chars().filter(char::is_ascii_digit).collect();
        self.chats
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (c.archived == self.archived_view || !q.is_empty())
                    && (q.is_empty()
                    || c.name.to_lowercase().contains(&q)
                    || (digits.len() >= 3 && c.jid.contains(&digits)))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn is_open(&self, jid: &str) -> bool {
        self.open.as_ref().is_some_and(|o| o.jid == jid)
    }

    /// Opens a chat. `insert` puts the caret in the composer; otherwise Normal mode browses it.
    pub fn open_chat(&mut self, jid: String, name: String, insert: bool, tx: &mut Tx) {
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
            }
            self.messages = self.msg_cache.take(&jid).unwrap_or_default();
            self.msg_range = 0..0;
            self.msel = None;
            self.viewer = None;
            self.send(Command::Open { jid: jid.clone() });
            if jid.ends_with("@g.us") {
                self.send(Command::Members { jid: jid.clone() });
            }
            if let Some(c) = self.chats.iter_mut().find(|c| c.jid == jid) {
                c.unread = 0;
            }
            tx.set_title(format!("{} · Keely", format::name(&name, self.sensor)));
            notify::clear(&jid);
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
        // In the Simple style an open chat is always ready to type in.
        if insert || picked || self.style.is_simple() {
            self.insert_composer(tx);
        } else {
            self.normal(Pane::Chat, tx);
        }
    }

    /// Leaves the open chat for the welcome screen, keeping its draft and messages for later.
    pub fn close_chat(&mut self, tx: &mut Tx) {
        self.close_schedule();
        let Some(prev) = self.open.take() else { return };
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
        self.mode = Mode::Insert;
        self.pane = Pane::Chat;
        tx.focus("composer", false);
    }

    pub fn insert_search(&mut self, tx: &mut Tx) {
        self.sched_view = false;
        self.themes.open = false;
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

    /// Loads the photos the open chat shows that aren't loaded yet.
    fn sync_images(&mut self) {
        let Some(cache) = &self.cache else { return };
        if let Some(v) = &mut self.viewer
            && v.image.is_none()
            && let Some(path) = self.messages.get(v.idx).and_then(Msg::image_path)
        {
            v.image = Some(cache.file(path, 2400.0, 2.0));
        }
        for c in &self.chats {
            if !c.avatar.is_empty() && !self.avatars.contains_key(&c.avatar) {
                self.avatars.insert(c.avatar.clone(), cache.file_scaled(&c.avatar, 48.0, 2.0));
            }
        }
        if self.avatars.len() > self.chats.len() + 32 {
            let live: std::collections::HashSet<&str> = self.chats.iter().map(|c| c.avatar.as_str()).collect();
            self.avatars.retain(|k, _| live.contains(k.as_str()));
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
        // Keep few decoded photos: those near view, and the recent ones of chats left lately.
        if self.imgs.len() > 48 {
            let live: std::collections::HashSet<&str> = self.messages[near.clone()]
                .iter()
                .filter_map(Msg::image_path)
                .chain(self.msg_cache.paths().take(24))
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
        let options = rune::FileDialogOptions { title: "Kirim file".into(), ..Default::default() };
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
        self.send(Command::Download { jid, id });
        self.notify("Downloading…", tx);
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
            tx.set_title(format!("{} · Keely", format::name(&o.name, self.sensor)));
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
            tx.copy(m.text.clone());
            self.notify("Message copied", tx);
        }
    }

    /// Opens the chat at `i` in the filtered list.
    pub fn open_visible(&mut self, i: usize, insert: bool, tx: &mut Tx) {
        let visible = self.visible();
        if let Some(&ci) = visible.get(i) {
            self.cursor = i;
            let c = &self.chats[ci];
            let (jid, name) = (c.jid.clone(), c.name.clone());
            self.open_chat(jid, name, insert, tx);
        }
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
        if let Some(i) = visible.iter().position(|&i| (self.chats[i].unread > 0 || self.chats[i].marked_unread) && !self.is_open(&self.chats[i].jid)) {
            self.open_visible(i, false, tx);
        } else {
            self.notify("No unread chats", tx);
        }
    }

    pub fn send_draft(&mut self, tx: &mut Tx) {
        let text = self.draft.text.trim().to_owned();
        let Some(open) = &self.open else { return };
        if let Some(f) = self.forward.clone() {
            if !matches!(self.conn, Conn::Ready) {
                self.notify("Not connected. Messages can't be sent yet.", tx);
                return;
            }
            self.send(Command::Forward { jid: open.jid.clone(), from: f.from, id: f.id, text });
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
            return;
        }
        if !matches!(self.conn, Conn::Ready) {
            self.notify("Not connected. Messages can't be sent yet.", tx);
            return;
        }
        let jid = open.jid.clone();
        match self.editing.take() {
            Some(id) => self.send(Command::Edit { jid, id, text }),
            None => {
                let reply = self.reply.take().unwrap_or_default();
                let mut text = text;
                let mentions = self.take_tags(&mut text);
                self.send(Command::Send { jid, text, reply, mentions });
            }
        }
        self.draft.clear();
        tx.scroll_to_bottom("messages");
    }

    pub fn start_new_chat(&mut self, tx: &mut Tx) {
        let phone = self.phone.text.trim().to_owned();
        if phone.is_empty() || self.checking {
            return;
        }
        self.checking = true;
        self.send(Command::Start { phone });
        tx.instant();
    }

    pub fn close_dialog(&mut self, tx: &mut Tx) {
        self.dialog = None;
        self.checking = false;
        self.rest(self.pane, tx);
    }

    pub fn show_dialog(&mut self, d: Dialog, tx: &mut Tx) {
        if matches!(d, Dialog::NewChat) {
            self.phone.clear();
            self.checking = false;
        }
        self.dialog = Some(d);
        tx.instant();
    }

    pub fn relink(&mut self) {
        self.conn = Conn::Connecting;
        self.send(Command::Relink);
    }

    pub fn logout(&mut self, tx: &mut Tx) {
        self.send(Command::Logout);
        self.dialog = None;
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
            if let (true, Some(open)) = (on, &self.open) {
                notify::clear(&open.jid);
            }
            self.send(Command::Focus { on });
        }
    }

    fn apply(&mut self, ev: Event, tx: &mut Tx) {
        match ev {
            Event::State { state, qr, linked } => {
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
            }
            Event::Chats { chats } => {
                self.chats = chats;
                self.chats_rev += 1;
                if let Some(o) = &mut self.open
                    && let Some(c) = self.chats.iter_mut().find(|c| c.jid == o.jid)
                {
                    o.name.clone_from(&c.name);
                    if self.focused {
                        c.unread = 0;
                    }
                }
                self.cursor = self.cursor.min(self.visible().len().saturating_sub(1));
                self.sync_images();
            }
            Event::History { jid, messages } => {
                if self.is_open(&jid) {
                    let viewing = self.viewer.as_ref().and_then(|v| self.messages.get(v.idx)).map(|m| m.id.clone());
                    self.messages = messages;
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
            Event::Msg { jid, msg, new } => {
                // Notify unless the chat is in front of you; a revoked or empty message says nothing.
                if new && (!self.focused || !self.is_open(&jid)) && msg.kind != "revoked" {
                    notify::post(self.chats.iter().find(|c| c.jid == jid), &jid, &msg, self.sensor);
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
                        // A file asked for shows once its download lands.
                        if !msg.file.is_empty() && self.messages[i].file.is_empty() && self.downloading.remove(&msg.id) {
                            self.show_file(&msg.file, &msg.line(), tx);
                        }
                        self.messages[i] = msg;
                    }
                    None => {
                        let mine = msg.from_me;
                        let at_end = self.msel.is_some_and(|i| i + 1 == self.messages.len());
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
            Event::Resolved { jid, name } => {
                self.dialog = None;
                self.checking = false;
                self.search.clear();
                self.open_chat(jid, name, true, tx);
            }
            Event::Members { jid, members } => {
                self.members.insert(jid, members);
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
            Event::Error { text } => {
                self.checking = false;
                self.notify(text, tx);
            }
        }
    }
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
            assert!(s.dialog.is_none() && s.picking.is_some());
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
            assert!(s.toast.is_none() && s.dialog.is_none());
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
            assert!(s.style == Style::Vim);
            s.close_dialog(tx);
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
        rt.update(|s, tx| s.apply(Event::Msg { jid: "1@s.whatsapp.net".into(), msg: long("new"), new: true }, tx));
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
    let ready = s.imgs.values().chain(s.avatars.values()).filter(|i| i.is_ready()).count()
        + s.thumbs.values().filter(|t| t.image().is_some()).count()
        + s.viewer.as_ref().and_then(|v| v.image.as_ref()).is_some_and(Image::is_ready) as usize;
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
    let app = App::new(spec)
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
        });
        start_bridge(handle.clone());
    })
    .run();
}
