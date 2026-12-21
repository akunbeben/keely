//! The WhatsApp side runs as a child process (`bridge/`, Go + whatsmeow). It reads JSON command
//! lines on stdin and writes JSON event lines on stdout; this module owns that pipe.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{self, Child, Stdio};
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Chat {
    pub jid: String,
    pub name: String,
    pub last_ts: i64,
    pub last_text: String,
    #[serde(default)]
    pub last_kind: String,
    pub last_from_me: bool,
    #[serde(default)]
    pub last_status: i8,
    /// Who sent the last message, in a group.
    #[serde(default)]
    pub last_sender: String,
    pub unread: u32,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub marked_unread: bool,
    /// Someone wrote last and seems to wait for an answer, as the bridge judges it.
    #[serde(default)]
    pub needs_reply: bool,
    /// The profile or group picture on disk, if any.
    #[serde(default)]
    pub avatar: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Msg {
    pub id: String,
    pub from_me: bool,
    pub ts: i64,
    pub text: String,
    pub status: i8,
    /// "" for text, else "image", "sticker", "video", "document", "revoked", "call" or "audio".
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub w: u32,
    #[serde(default)]
    pub h: u32,
    /// The downloaded photo, once there.
    #[serde(default)]
    pub file: String,
    /// A blurry preview to show until `file` arrives.
    #[serde(default)]
    pub thumb: String,
    #[serde(default)]
    pub edited: bool,
    /// A document's caption; its `text` is the file name. For a call, how it went: its length,
    /// or "No answer"; empty on a missed incoming call.
    #[serde(default)]
    pub caption: String,
    /// File size in bytes, for videos and documents.
    #[serde(default)]
    pub size: u64,
    /// The message this one replies to, and what it said.
    #[serde(default)]
    pub quote_id: String,
    #[serde(default)]
    pub quote_text: String,
    #[serde(default)]
    pub quote_from_me: bool,
    #[serde(default)]
    pub forwarded: bool,
    #[serde(default)]
    pub quote_name: String,
    /// Who sent an incoming group message.
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub sender_name: String,
    /// Names tagged in the text, each shown there as "@Name".
    #[serde(default)]
    pub mentions: Vec<String>,
    /// The emoji under it, the most given first.
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    /// The link preview a text carries: the link as typed, its page's title and description.
    /// `thumb` is its picture.
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub link_title: String,
    #[serde(default)]
    pub link_text: String,
}

/// An emoji under a message: how many gave it, and whether the user did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub n: u32,
    #[serde(default)]
    pub mine: bool,
}

/// A message a search found, with the chat it's in.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Hit {
    pub jid: String,
    pub name: String,
    pub msg: Msg,
}

/// A group member, for tagging.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Member {
    pub jid: String,
    pub name: String,
}

/// A message waiting to go at `at`, kept and sent by the bridge. `state` is "waiting",
/// "sending", "missed", "failed" or "unknown"; a sent one leaves the list.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Scheduled {
    pub id: String,
    pub jid: String,
    pub text: String,
    #[serde(default)]
    pub reply: String,
    #[serde(default)]
    pub mentions: Vec<Member>,
    /// Copies of the files it sends, kept by the bridge.
    #[serde(default)]
    pub files: Vec<String>,
    /// The message it forwards, as it was when scheduled. Its text follows, quoting it.
    #[serde(default)]
    pub forward: Option<Msg>,
    pub at: i64,
    pub state: String,
}

/// What an agent asks of a chat's composer. `op` is "read", "add" or "replace"; a replace names
/// the `rev` of the composer it read, so it never overwrites what the user typed since.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DraftReq {
    pub id: String,
    pub op: String,
    pub jid: String,
    pub text: String,
    pub reply: String,
    pub files: Vec<String>,
    pub rev: String,
}

/// What an agent asks of local.json. `op` is mute, unmute, mark_handled, remind, clear_reminder,
/// save or unsave; `id`, `line` and `ts` name a message when the op is about one.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LocalReq {
    /// Answers it.
    pub req: String,
    pub op: String,
    pub jid: String,
    /// The chat's name.
    pub name: String,
    pub id: String,
    pub line: String,
    pub ts: i64,
    pub at: i64,
}

/// The composer after a draft event, or the `error` that left it as it was.
#[derive(Debug, Default, Serialize)]
pub struct DraftAnswer {
    pub text: String,
    pub reply: String,
    pub files: Vec<String>,
    pub rev: String,
    pub error: String,
}

impl Msg {
    /// One line of what it holds.
    pub fn line(&self) -> String {
        match (self.kind.as_str(), self.text.is_empty()) {
            ("image", true) => "Photo".into(),
            ("video", true) => "Video".into(),
            ("sticker", _) => "Sticker".into(),
            ("audio", _) => "Voice message".into(),
            _ => self.text.replace('\n', " "),
        }
    }

    /// A text that carries a link preview.
    pub fn has_link_preview(&self) -> bool {
        self.kind.is_empty() && !self.link.is_empty() && !(self.link_title.is_empty() && self.link_text.is_empty())
    }

    /// A photo or sticker, which the viewer shows.
    pub fn is_media(&self) -> bool {
        matches!(self.kind.as_str(), "image" | "sticker")
    }

    /// A deleted message or a call: nothing to reply to, forward, edit or copy.
    pub fn is_event(&self) -> bool {
        matches!(self.kind.as_str(), "revoked" | "call")
    }

    /// A voice message or other sound, which plays in its bubble.
    pub fn is_audio(&self) -> bool {
        self.kind == "audio"
    }

    /// A video or document, which Quick Look or the system's app shows.
    pub fn is_file(&self) -> bool {
        matches!(self.kind.as_str(), "video" | "document")
    }

    /// The best picture on disk for this message: the photo, else its preview. A video shows
    /// its preview only.
    pub fn image_path(&self) -> Option<&str> {
        match self.kind.as_str() {
            "image" | "sticker" => [&self.file, &self.thumb].into_iter().find(|p| !p.is_empty()).map(String::as_str),
            "video" | "document" => Some(self.thumb.as_str()).filter(|p| !p.is_empty()),
            "" if self.has_link_preview() => Some(self.thumb.as_str()).filter(|p| !p.is_empty()),
            _ => None,
        }
    }
}

pub const STATUS_FAILED: i8 = -1;
pub const STATUS_PENDING: i8 = 0;
pub const STATUS_DELIVERED: i8 = 2;
pub const STATUS_READ: i8 = 3;

// Events pass through once, so a large message variant costs nothing worth boxing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Event {
    State {
        state: String,
        #[serde(default)]
        qr: String,
        /// A saved session is reconnecting: no QR code is coming.
        #[serde(default)]
        linked: bool,
    },
    Chats { chats: Vec<Chat> },
    History { jid: String, messages: Vec<Msg> },
    Msg {
        jid: String,
        msg: Msg,
        /// Just arrived from someone else, so the UI may notify.
        #[serde(default)]
        new: bool,
        /// It calls for the user by name: a tag, or in a group an answer to their message.
        #[serde(default)]
        mention: bool,
    },
    Typing {
        jid: String,
        on: bool,
        #[serde(default)]
        name: String,
    },
    Resolved { jid: String, name: String },
    /// The page of chat `jid` before the oldest message loaded. `more`: there is more before it.
    Older {
        jid: String,
        messages: Vec<Msg>,
        #[serde(default)]
        more: bool,
    },
    /// The messages around message `id`, to show in place of what's loaded. `newer`: the chat
    /// goes on past them.
    Around {
        jid: String,
        id: String,
        messages: Vec<Msg>,
        #[serde(default)]
        newer: bool,
    },
    /// What `Command::Search` with this text found, newest first.
    Found { query: String, items: Vec<Hit> },
    /// The address book, for starting a chat by name.
    Contacts { items: Vec<Member> },
    /// One part of a chat's gallery, newest first.
    Gallery { jid: String, part: String, items: Vec<Msg> },
    Deleted { jid: String, id: String },
    Members { jid: String, members: Vec<Member> },
    /// Pictures of people who write in groups, by JID. An empty path: the picture was removed.
    Faces { items: std::collections::HashMap<String, String> },
    Scheduled { items: Vec<Scheduled> },
    /// What `Command::ThemeSearch` with this text found.
    ThemeResults { query: String, items: Vec<crate::themes::Found> },
    /// The themes an install or import read.
    ThemesAdded { themes: Vec<crate::vscode::Theme> },
    /// The last theme command failed.
    ThemeFailed { text: String },
    /// An AI agent reads or writes a chat's composer. `Command::DraftDone` answers it by `id`.
    Draft(DraftReq),
    /// An AI agent changes what Keely keeps for the user alone. `Command::LocalDone` answers it.
    Local(LocalReq),
    /// The preview of a link as typed. `image` is its picture on disk, "" for none.
    LinkPreview {
        link: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        image: String,
        #[serde(default)]
        failed: bool,
    },
    Error { text: String },
}

#[derive(Debug, Serialize)]
#[serde(tag = "c", rename_all = "snake_case")]
pub enum Command {
    Open { jid: String },
    /// Shows chat `jid` without reading it: its messages stay unread here and on WhatsApp.
    Peek { jid: String },
    Focus { on: bool },
    /// A `link` in `text` goes with its preview, "" for none.
    Send { jid: String, text: String, reply: String, mentions: Vec<Member>, link: String },
    /// Asks for the preview of a link as typed; `Event::LinkPreview` answers.
    LinkPreview { link: String },
    Members { jid: String },
    SendFile { jid: String, path: String, text: String, reply: String, mentions: Vec<Member> },
    Download { jid: String, id: String },
    /// Downloads a photo or sticker that came into view, once; one that failed stays failed.
    Fetch { jid: String, id: String },
    Edit { jid: String, id: String, text: String, mentions: Vec<Member> },
    /// Puts emoji `text` under message `id`. The one already given takes it back.
    React { jid: String, id: String, text: String },
    /// `on`: for everyone, else for this account only.
    Delete { jid: String, id: String, on: bool },
    /// `text` follows as a reply that quotes the forward, unless it's empty. The bridge finds its tags.
    Forward { jid: String, from: String, id: String, text: String },
    /// Sends `files` (the first captioned with `text`) or `text` alone at `at` (Unix seconds),
    /// if the app is running and online then.
    Schedule { jid: String, text: String, reply: String, mentions: Vec<Member>, files: Vec<String>, at: i64 },
    /// `Forward` at `at`.
    ScheduleForward { jid: String, from: String, id: String, text: String, at: i64 },
    /// Rewrites scheduled message `id` before any of it went.
    ScheduleUpdate { id: String, jid: String, text: String, reply: String, mentions: Vec<Member>, files: Vec<String>, at: i64 },
    /// Makes a scheduled message due now.
    ScheduleSend { id: String },
    /// `on`: keep its files, which went back into the draft.
    ScheduleCancel { id: String, on: bool },
    /// Answers draft event `id`.
    DraftDone { id: String, draft: DraftAnswer },
    /// Answers local event `id`: `error` is "" when it was done.
    LocalDone { id: String, error: String },
    Pin { jid: String, on: bool },
    Archive { jid: String, on: bool },
    /// `on`: mark read, else unread.
    Mark { jid: String, on: bool },
    DeleteChat { jid: String },
    ClearChat { jid: String },
    Start { phone: String },
    /// Asks for the page before message `id`, the oldest one loaded.
    Older { jid: String, id: String },
    /// Asks for the messages around message `id`.
    Around { jid: String, id: String },
    /// Searches message text in every chat.
    Search { text: String, jid: String },
    Contacts,
    /// Asks for part `text` ("media", "docs" or "links") of a chat's gallery.
    Gallery { jid: String, text: String },
    /// Finds theme extensions on Open VSX, by words, name or link.
    ThemeSearch { text: String },
    ThemeInstall { id: String },
    /// Reads a .vsix package or a theme file.
    ThemeImport { path: String },
    Relink,
    Logout,
}

/// Sends commands to the bridge. Cloning shares the same pipe.
#[derive(Clone)]
pub struct Bridge {
    tx: mpsc::Sender<String>,
}

impl Bridge {
    pub fn send(&self, cmd: Command) {
        if let Ok(line) = serde_json::to_string(&cmd) {
            let _ = self.tx.send(line);
        }
    }
}

/// The bridge binary: `KEELY_BRIDGE`, else `keely-bridge` beside this executable (a bundled app),
/// else the one `build.rs` compiled.
fn bridge_path() -> PathBuf {
    if let Some(p) = std::env::var_os("KEELY_BRIDGE") {
        return p.into();
    }
    let name = if cfg!(windows) { "keely-bridge.exe" } else { "keely-bridge" };
    if let Some(beside) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name)))
        && beside.is_file()
    {
        return beside;
    }
    PathBuf::from(env!("KEELY_BRIDGE_BUILT"))
}

pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("KEELY_DATA") {
        return p.into();
    }
    rune::dirs::AppDirs::new("keely")
        .map(|d| d.data().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".keely"))
}

/// Starts the bridge. `on_event` runs on a reader thread for each event, and once with `None`
/// when the bridge exits.
pub fn spawn(on_event: impl Fn(Option<Event>) + Send + 'static) -> std::io::Result<Bridge> {
    let mut child: Child = process::Command::new(bridge_path())
        .arg("-data")
        .arg(data_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::Builder::new().name("bridge-writer".into()).spawn(move || {
        for line in rx {
            if writeln!(stdin, "{line}").and_then(|_| stdin.flush()).is_err() {
                break;
            }
        }
    })?;
    std::thread::Builder::new().name("bridge-reader".into()).spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str::<Event>(&line) {
                Ok(ev) => on_event(Some(ev)),
                Err(e) => eprintln!("keely: bad bridge event: {e}"),
            }
        }
        let _ = child.wait();
        on_event(None);
    })?;
    Ok(Bridge { tx })
}
