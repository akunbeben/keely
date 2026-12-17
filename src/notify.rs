//! OS notifications for messages that arrive while you're elsewhere, with a quick reply.

use rune::{AppHandle, Tx};
use rune_notify::{Click, Identity, Notification};

use crate::bridge::{Chat, Command, Msg};
use crate::{State, format};

const APP_ID: &str = "app.keely";

/// Gives the app its notification identity (Windows) and routes clicks back to the window.
pub fn install(handle: AppHandle<State>) {
    let _ = rune_notify::register(&Identity::new(APP_ID, "Keely"));
    rune_notify::on_click(move |click: Click| {
        let Some(jid) = click.get("jid").map(str::to_owned) else { return };
        let reply = click.input("reply").map(str::trim).filter(|r| !r.is_empty()).map(str::to_owned);
        let id = click.get("id").map(str::to_owned);
        handle.update(move |s: &mut State, tx: &mut Tx| match reply {
            // Answered from the notification: send without bringing the window up.
            Some(text) => {
                let reply = id.unwrap_or_default();
                s.send_cmd(Command::Send { jid, text, reply, mentions: Vec::new() });
            }
            None => {
                rune_notify::bring_to_front();
                let name = s.chats.iter().find(|c| c.jid == jid).map(|c| c.name.clone()).unwrap_or_default();
                s.search.clear();
                s.open_chat(jid, name, true, tx);
            }
        });
    });
}

/// The line a notification shows for a message.
fn body(m: &Msg, group: bool) -> String {
    let text = format::parse(&m.text, &format::Colors { link: rune::Color::BLACK, code_bg: rune::Color::BLACK }).text;
    let text = match m.kind.as_str() {
        "image" if text.is_empty() => "📷 Photo".to_owned(),
        "image" => format!("📷 {text}"),
        "sticker" => "Sticker".to_owned(),
        "video" if text.is_empty() => "🎥 Video".to_owned(),
        "video" => format!("🎥 {text}"),
        "document" => format!("📄 {text}"),
        _ => text,
    };
    if group && !m.sender_name.is_empty() { format!("{}: {text}", format::phone(&m.sender_name)) } else { text }
}

/// Posts a notification for `m` in `chat`, off the UI thread (Linux may wait on the session bus).
/// In sensor mode the notification names the chat but shows no message or picture.
pub fn post(chat: Option<&Chat>, jid: &str, m: &Msg, sensor: bool) {
    let group = jid.ends_with("@g.us");
    let title = format::name(chat.map_or(&m.sender_name, |c| &c.name), sensor);
    let mut note = Notification::new(m.id.clone(), title)
        .body(if sensor { "New message".to_owned() } else { body(m, group) })
        .group(jid.to_owned())
        .info("jid", jid.to_owned())
        .info("id", m.id.clone())
        .reply("reply", "Reply…", "Send")
        .sound(true);
    if let Some(avatar) = chat.map(|c| c.avatar.clone()).filter(|a| !a.is_empty() && !sensor) {
        note = note.avatar(rune_notify::NotificationImage::path(avatar));
    }
    let _ = rune::task::spawn("keely notify", move || {
        rune_notify::post(&note);
    });
}

/// Posts the reminder set for chat `jid`. A click opens the chat.
pub fn remind(jid: &str, name: &str) {
    let note = Notification::new(format!("remind/{jid}"), name.to_owned()).body("Reminder".to_owned()).group(jid.to_owned()).info("jid", jid.to_owned()).sound(true);
    let _ = rune::task::spawn("keely remind", move || {
        rune_notify::post(&note);
    });
}

/// Clears a chat's delivered notifications once it's read here.
pub fn clear(jid: &str) {
    let jid = jid.to_owned();
    let _ = rune::task::spawn("keely notify clear", move || rune_notify::remove_group(&jid));
}
