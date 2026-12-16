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
            _ => self.text.replace('\n', " "),
        }
    }

    /// A photo or sticker, which the viewer shows.
    pub fn is_media(&self) -> bool {
        matches!(self.kind.as_str(), "image" | "sticker")
    }

    /// A deleted message or a call: nothing to reply to, forward, edit or copy.
    pub fn is_event(&self) -> bool {
        matches!(self.kind.as_str(), "revoked" | "call")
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
            _ => None,
        }
    }
}

pub const STATUS_FAILED: i8 = -1;
pub const STATUS_PENDING: i8 = 0;
pub const STATUS_DELIVERED: i8 = 2;
pub const STATUS_READ: i8 = 3;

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
    },
    Typing {
        jid: String,
        on: bool,
        #[serde(default)]
        name: String,
    },
    Resolved { jid: String, name: String },
    Deleted { jid: String, id: String },
    Members { jid: String, members: Vec<Member> },
    Scheduled { items: Vec<Scheduled> },
    /// What `Command::ThemeSearch` with this text found.
    ThemeResults { query: String, items: Vec<crate::themes::Found> },
    /// The themes an install or import read.
    ThemesAdded { themes: Vec<crate::vscode::Theme> },
    /// The last theme command failed.
    ThemeFailed { text: String },
    /// An AI agent reads or writes a chat's composer. `Command::DraftDone` answers it by `id`.
    Draft(DraftReq),
    Error { text: String },
}

#[derive(Debug, Serialize)]
#[serde(tag = "c", rename_all = "snake_case")]
pub enum Command {
    Open { jid: String },
    Focus { on: bool },
    Send { jid: String, text: String, reply: String, mentions: Vec<Member> },
    Members { jid: String },
    SendFile { jid: String, path: String, text: String, reply: String, mentions: Vec<Member> },
    Download { jid: String, id: String },
    Edit { jid: String, id: String, text: String },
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
    Pin { jid: String, on: bool },
    Archive { jid: String, on: bool },
    /// `on`: mark read, else unread.
    Mark { jid: String, on: bool },
    DeleteChat { jid: String },
    ClearChat { jid: String },
    Start { phone: String },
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
