//! Modal sheets: keyboard help, a new chat by number, confirmations and the forward picker.

use rune::{Color, El, Tx, col, el, row, spacer, text, text_input};

use crate::theme::{Pal, ty};
use crate::ui::{Btn, button, kbd};
use crate::actions::{ChatAct, Confirm};
use crate::ui::avatar_pic;
use crate::{Dialog, State, format, keys};

pub fn view(s: &State, d: &Dialog, p: &Pal) -> El {
    let card = match d {
        Dialog::Help => help(p),
        Dialog::NewChat => new_chat(s, p),
        Dialog::Confirm(c) => confirm(c, s.sensor, p),
        Dialog::DeleteMsg { idx, everyone } => delete_msg(*idx, *everyone, p),
        Dialog::Forward { .. } => forward(s, p),
    };
    el().key("scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(p.scrim)
        .child(
            card.role("dialog")
                .min_w(440.0)
                .padding(24.0)
                .gap(16.0)
                .radius(18.0)
                .fill(p.sidebar)
                .border(1.0, p.line)
                .shadow(20.0, 50.0, p.shadow)
                .modal_tx(true, State::close_dialog)
                .on_escape(State::close_dialog)
                .transition(rune::Transition::scale(0.96)),
        )
}

pub fn title(label: &str, p: &Pal) -> El {
    row().w_full().gap(16.0).center_y()
        .child(text(label.to_owned()).font(ty::H2).color(p.text).role("heading").shrink().wrap())
        .child(spacer())
        .child(
            el().key("close").role("button").label("Close").size(28.0, 28.0).radius(14.0).center()
                .hover_fill(p.hover)
                .child(text("✕").font(ty::SMALL).color(p.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.close_dialog(tx)),
        )
}

fn help(p: &Pal) -> El {
    let mut groups = row().w_full().gap(28.0).items_start();
    let mut left = col().grow(1.0).shrink().gap(2.0);
    let mut right = col().grow(1.0).shrink().gap(14.0);
    for (gi, (group, items)) in keys::SHORTCUTS.iter().enumerate() {
        let mut list = col().w_full().gap(2.0).child(text(*group).font(ty::BADGE).color(p.accent).pb(4.0));
        for (k, what) in *items {
            list = list.child(
                row().w_full().h(30.0).gap(12.0).center_y()
                    .child(text(*what).font(ty::PREVIEW).color(p.text).grow(1.0).shrink().truncate())
                    .child(kbd(k, p)),
            );
        }
        if gi == 0 { left = left.child(list) } else { right = right.child(list) }
    }
    groups = groups.child(left).child(right);
    col().key("help-sheet")
        .w(720.0)
        .child(title("Shortcuts", p))
        .child(groups)
        .child(el().w_full().h(1.0).fill(p.line))
        .child(
            row().w_full().justify_end()
                .child(
                    button("logout", "Log out", None, Btn::Secondary, p)
                        .on_press(|s: &mut State, tx: &mut Tx| s.logout(tx)),
                ),
        )
}

fn new_chat(s: &State, p: &Pal) -> El {
    let field = text_input(&s.phone, ty::BODY)
        .key("phone")
        .label("Phone number")
        .placeholder("+1 555 123 4567", p.faint)
        .color(p.text)
        .caret_color(p.accent)
        .autofocus()
        .w_full()
        .h(42.0)
        .px(14.0)
        .align_y(rune::Align::Center)
        .radius(10.0)
        .fill(p.field)
        .border(1.0, p.line)
        .focus_border(p.accent)
        .on_edit(|s: &mut State| &mut s.phone)
        .on_submit(|s: &mut State, tx: &mut Tx| s.start_new_chat(tx));
    let label = if s.checking { "Checking…" } else { "Start chat" };
    col().key("new-chat-sheet")
        .child(title("New chat", p))
        .child(text("Include the country code").font(ty::PREVIEW).color(p.muted).wrap())
        .child(field)
        .child(
            row().w_full().gap(10.0).justify_end()
                .child(button("cancel", "Cancel", None, Btn::Secondary, p).on_press(|s: &mut State, tx: &mut Tx| s.close_dialog(tx)))
                .child(
                    button("start", label, None, Btn::Primary, p)
                        .opacity(if s.checking { 0.7 } else { 1.0 })
                        .on_press(|s: &mut State, tx: &mut Tx| s.start_new_chat(tx)),
                ),
        )
}

fn confirm(c: &Confirm, sensor: bool, p: &Pal) -> El {
    let name = format::name(&c.name, sensor);
    let (head, body, label) = match c.act {
        ChatAct::Delete => (
            format!("Delete chat with {name}?"),
            "All messages in this chat are deleted from all your devices. The other person keeps their copy.",
            "Delete chat",
        ),
        ChatAct::Clear => (
            format!("Clear chat with {name}?"),
            "All messages are deleted. The chat stays in the list.",
            "Clear",
        ),
    };
    col().key("confirm-sheet")
        .max_w(460.0)
        .child(title(&head, p))
        .child(text(body).font(ty::PREVIEW).color(p.muted).wrap())
        .child(
            row().w_full().gap(14.0).justify_end()
                .child(button("no", "Cancel", None, Btn::Secondary, p).on_press(|s: &mut State, tx: &mut Tx| s.close_dialog(tx)))
                .child(button("yes", label, Some("y"), Btn::Danger, p).on_press(|s: &mut State, tx: &mut Tx| s.confirm(tx))),
        )
}

fn delete_msg(idx: usize, everyone: bool, p: &Pal) -> El {
    let mut actions = row().w_full().gap(14.0).justify_end()
        .child(button("no", "Cancel", None, Btn::Secondary, p).on_press(|s: &mut State, tx: &mut Tx| s.close_dialog(tx)))
        .child(button("me", "Delete for me", Some("m"), Btn::Danger, p).on_press(move |s: &mut State, tx: &mut Tx| s.delete_msg(idx, false, tx)));
    if everyone {
        actions = actions.child(
            button("all", "Delete for everyone", Some("s"), Btn::Danger, p).on_press(move |s: &mut State, tx: &mut Tx| s.delete_msg(idx, true, tx)),
        );
    }
    col().key("delete-sheet")
        .child(title("Delete message?", p))
        .child(text(if everyone {
            "Delete for everyone also removes it from the other person's phone."
        } else {
            "The message is removed only from your devices."
        }).font(ty::PREVIEW).color(p.muted).wrap())
        .child(actions)
}

fn forward(s: &State, p: &Pal) -> El {
    let field = text_input(&s.fwd_query, ty::BODY)
        .key("fwd-query")
        .label("Search chats")
        .placeholder("Search chats", p.faint)
        .color(p.text)
        .caret_color(p.accent)
        .w_full()
        .h(40.0)
        .px(14.0)
        .radius(10.0)
        .fill(p.field)
        .align_y(rune::Align::Center)
        .on_edit(|s: &mut State| &mut s.fwd_query)
        .on_input_change(|s: &mut State, _: &mut Tx| s.fwd_cursor = 0)
        .on_submit(|s: &mut State, tx: &mut Tx| s.forward_pick(tx));
    let mut list = col().w_full().gap(1.0);
    for (pos, &i) in s.fwd_visible().iter().take(8).enumerate() {
        let c = &s.chats[i];
        let name = format::name(&c.name, s.sensor);
        let on = pos == s.fwd_cursor;
        list = list.child(
            row().key(format!("fwd/{}", c.jid)).w_full().h(48.0).px(10.0).gap(12.0).center_y().radius(10.0)
                .fill(if on { p.selected } else { Color::TRANSPARENT })
                .hover_fill(p.hover)
                .child(avatar_pic(s.avatars.get(&c.avatar).filter(|_| !s.sensor), &c.jid, &name, 32.0, p.dark))
                .child(text(name).font(ty::NAME).color(p.text).truncate().grow(1.0))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.fwd_cursor = pos;
                    s.forward_pick(tx);
                }),
        );
    }
    col().key("forward-sheet")
        .w(440.0)
        .child(title("Forward to…", p))
        .child(field)
        .child(list)
        .child(text("Ctrl-n  Ctrl-p to pick · Enter sends to the selected chat").font(ty::META).color(p.faint))
}
