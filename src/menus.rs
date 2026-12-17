//! Menus of a message or a chat, on right-click and from the row's menu button, with only what applies to what was clicked.

use rune::{PointerPress, PopupItem, PopupMenu, Tx};

use crate::State;
use crate::ask::What;
use crate::format;

pub fn message(s: &mut State, idx: usize, press: PointerPress, tx: &mut Tx) {
    let Some(m) = s.messages.get(idx) else { return };
    s.msel = Some(idx);
    let revoked = m.is_event();
    let links = format::links(&m.text);
    let mut menu = PopupMenu::new();
    if !revoked {
        for (_, emoji) in crate::actions::REACTIONS.iter().take(4) {
            let mine = m.reactions.iter().any(|r| r.mine && r.emoji == *emoji);
            menu = menu.item(PopupItem::new(format!("react/{emoji}"), if mine { format!("Remove {emoji}") } else { format!("React {emoji}") }));
        }
        menu = menu.separator().item(PopupItem::new("reply", "Reply"));
    }
    if m.is_media() {
        menu = menu.item(PopupItem::new("view", "View photo")).item(PopupItem::new("copy-photo", "Copy photo"));
    }
    if m.is_audio() {
        menu = menu.item(PopupItem::new("play", "Play"));
    }
    if m.is_file() {
        let quick_look = cfg!(target_os = "macos");
        if m.file.is_empty() {
            menu = menu.item(PopupItem::new("view-file", if quick_look { "Download and preview" } else { "Download and open" }));
        } else {
            if quick_look {
                menu = menu.item(PopupItem::new("view-file", "Preview"));
            }
            menu = menu.item(PopupItem::new("open-file", "Open in app"));
        }
    }
    if !m.text.is_empty() && !revoked && !m.is_audio() {
        menu = menu.item(PopupItem::new("copy", "Copy text"));
    }
    if s.can_edit(idx) {
        menu = menu.item(PopupItem::new("edit", "Edit"));
    }
    if !revoked {
        menu = menu.item(PopupItem::new("forward", "Forward"));
    }
    if !revoked {
        let saved = s.open.as_ref().is_some_and(|o| s.local.is_saved(&o.jid, &m.id));
        menu = menu
            .item(PopupItem::new("save", if saved { "Remove from saved" } else { "Save" }))
            .item(PopupItem::new("mark", if s.marks.contains(&m.id) { "Deselect" } else { "Select" }));
    }
    if !links.is_empty() {
        menu = menu.separator().item(PopupItem::new("link", "Open link")).item(PopupItem::new("copy-link", "Copy link"));
    }
    if !m.file.is_empty() {
        menu = menu.item(PopupItem::new("reveal", "Show in folder"));
    }
    if m.kind != "call" {
        menu = menu.separator().item(PopupItem::new("delete", "Delete…"));
    }
    let file = m.file.clone();
    let link = links.into_iter().next();
    tx.popup_menu(menu, press, move |s: &mut State, picked, tx: &mut Tx| match picked {
        Some("reply") => s.start_reply(idx, tx),
        Some(r) if r.starts_with("react/") => s.react(idx, &r["react/".len()..], tx),
        Some("view") => s.view_photo(idx),
        Some("view-file") => s.view_file(idx, tx),
        Some("play") => s.play_voice(idx, tx),
        Some("save") => s.toggle_saved(idx, tx),
        Some("mark") => s.toggle_mark(idx),
        Some("open-file") => s.open_in_app(&file, tx),
        Some("copy") => s.copy_text(tx),
        Some("copy-photo") => s.copy_photo(idx, tx),
        Some("edit") => s.start_edit(idx, tx),
        Some("forward") => s.start_forward(idx, tx),
        Some("link") => {
            if let Some(l) = &link {
                s.open_link(l, tx);
            }
        }
        Some("copy-link") => {
            if let Some(l) = link {
                tx.copy(l);
                s.notify("Link copied", tx);
            }
        }
        Some("reveal") => {
            let _ = tx.reveal_path(&file);
        }
        Some("delete") => s.ask_delete_msg(idx, tx),
        _ => {}
    });
}

pub fn chat(s: &mut State, jid: String, pos: usize, press: PointerPress, tx: &mut Tx) {
    let Some(c) = s.chats.iter().find(|c| c.jid == jid) else { return };
    let unread = c.unread > 0 || c.marked_unread;
    let name = c.name.clone();
    let mut menu = PopupMenu::new()
        .item(PopupItem::new("open", "Open chat"))
        .item(PopupItem::new("peek", "Peek without marking read"))
        .item(PopupItem::new("read", if unread { "Mark as read" } else { "Mark as unread" }))
        .item(PopupItem::new("pin", if c.pinned { "Unpin" } else { "Pin" }))
        .item(PopupItem::new("archive", if c.archived { "Unarchive" } else { "Archive" }));
    let now = crate::organize::now();
    menu = menu.separator().item(PopupItem::new("mute", if s.local.muted(&jid) { "Unmute" } else { "Mute" }));
    if s.local.waiting(c, now) {
        menu = menu.item(PopupItem::new("handled", "Mark as handled"));
    }
    menu = menu
        .item(PopupItem::new("remind/1", "Remind me in 1 hour"))
        .item(PopupItem::new("remind/e", "Remind me this evening"))
        .item(PopupItem::new("remind/t", "Remind me tomorrow"))
        .separator();
    let phone = jid.strip_suffix("@s.whatsapp.net").map(|u| format!("+{u}"));
    if phone.is_some() {
        menu = menu.item(PopupItem::new("copy-phone", "Copy number"));
    }
    menu = menu.item(PopupItem::new("gallery", "Media, docs and links"));
    if s.is_open(&jid) {
        menu = menu.item(PopupItem::new("close", "Close chat"));
    }
    menu = menu.separator().item(PopupItem::new("clear", "Clear chat…"));
    // WhatsApp deletes a group chat only after leaving the group.
    if !crate::ui::is_group(&jid) {
        menu = menu.item(PopupItem::new("delete", "Delete chat…"));
    }
    tx.popup_menu(menu, press, move |s: &mut State, picked, tx: &mut Tx| match picked {
        Some("open") => s.open_visible(pos, true, tx),
        Some("peek") => {
            let name = s.chats.iter().find(|c| c.jid == jid).map(|c| c.name.clone()).unwrap_or_default();
            s.peek_chat(jid.clone(), name, tx);
        }
        Some("read") => s.toggle_read(&jid),
        Some("pin") => s.toggle_pin(&jid),
        Some("archive") => s.toggle_archive(&jid, tx),
        Some("mute") => s.toggle_mute(&jid, tx),
        Some("handled") => s.mark_handled(&jid, tx),
        Some(r) if r.starts_with("remind/") => s.snooze(&jid, r.chars().last().unwrap_or(' '), tx),
        Some("copy-phone") => {
            if let Some(p) = phone {
                tx.copy(p);
                s.notify("Number copied", tx);
            }
        }
        Some("gallery") => {
            s.cursor = pos;
            s.pane = crate::Pane::List;
            s.open_gallery(tx);
        }
        Some("close") => s.close_chat(tx),
        Some("clear") => s.ask_chat(What::ClearChat, jid, name, tx),
        Some("delete") => s.ask_chat(What::DeleteChat, jid, name, tx),
        _ => {}
    });
}
