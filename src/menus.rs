//! Menus of a message or a chat, on right-click and from the row's menu button, with only what applies to what was clicked.

use rune::{PointerPress, PopupItem, PopupMenu, Tx};

use crate::State;
use crate::actions::ChatAct;
use crate::format;

pub fn message(s: &mut State, idx: usize, press: PointerPress, tx: &mut Tx) {
    let Some(m) = s.messages.get(idx) else { return };
    s.msel = Some(idx);
    let revoked = m.is_event();
    let links = format::links(&m.text);
    let mut menu = PopupMenu::new();
    if !revoked {
        menu = menu.item(PopupItem::new("reply", "Reply"));
    }
    if m.is_media() {
        menu = menu.item(PopupItem::new("view", "View photo")).item(PopupItem::new("copy-photo", "Copy photo"));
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
    if !m.text.is_empty() && !revoked {
        menu = menu.item(PopupItem::new("copy", "Copy text"));
    }
    if s.can_edit(idx) {
        menu = menu.item(PopupItem::new("edit", "Edit"));
    }
    if !revoked {
        menu = menu.item(PopupItem::new("forward", "Forward"));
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
        Some("view") => s.view_photo(idx),
        Some("view-file") => s.view_file(idx, tx),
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

pub fn chat(s: &State, jid: String, pos: usize, press: PointerPress, tx: &mut Tx) {
    let Some(c) = s.chats.iter().find(|c| c.jid == jid) else { return };
    let unread = c.unread > 0 || c.marked_unread;
    let name = c.name.clone();
    let mut menu = PopupMenu::new()
        .item(PopupItem::new("open", "Open chat"))
        .item(PopupItem::new("read", if unread { "Mark as read" } else { "Mark as unread" }))
        .item(PopupItem::new("pin", if c.pinned { "Unpin" } else { "Pin" }))
        .item(PopupItem::new("archive", if c.archived { "Unarchive" } else { "Archive" }));
    let phone = jid.strip_suffix("@s.whatsapp.net").map(|u| format!("+{u}"));
    if phone.is_some() {
        menu = menu.item(PopupItem::new("copy-phone", "Copy number"));
    }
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
        Some("read") => s.toggle_read(&jid),
        Some("pin") => s.toggle_pin(&jid),
        Some("archive") => s.toggle_archive(&jid, tx),
        Some("copy-phone") => {
            if let Some(p) = phone {
                tx.copy(p);
                s.notify("Number copied", tx);
            }
        }
        Some("close") => s.close_chat(tx),
        Some("clear") => s.ask_chat(ChatAct::Clear, jid, name, tx),
        Some("delete") => s.ask_chat(ChatAct::Delete, jid, name, tx),
        _ => {}
    });
}
