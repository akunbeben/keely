//! Modal sheets: keyboard style and help, a new chat by number and confirmations.

use rune::{El, Tx, col, el, row, spacer, text, text_input};

use crate::theme::{Pal, ty};
use crate::ui::{Btn, button, kbd};
use crate::actions::{ChatAct, Confirm};
use crate::simple::Style;
use crate::{Dialog, State, format, keys};

pub fn view(s: &State, d: &Dialog, p: &Pal) -> El {
    let card = match d {
        Dialog::Help => help(s.style, p),
        Dialog::NewChat => new_chat(s, p),
        Dialog::Confirm(c) => confirm(c, s.sensor, s.style, p),
        Dialog::DeleteMsg { idx, everyone } => delete_msg(*idx, *everyone, s.style, p),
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
    title_with(label, el(), p)
}

/// A sheet's title row, with `extra` beside the close button.
fn title_with(label: &str, extra: El, p: &Pal) -> El {
    row().w_full().gap(16.0).center_y()
        .child(text(label.to_owned()).font(ty::H2).color(p.text).role("heading").shrink().wrap())
        .child(spacer())
        .child(extra)
        .child(
            el().key("close").role("button").label("Close").size(28.0, 28.0).radius(14.0).center()
                .hover_fill(p.hover)
                .child(text("✕").font(ty::SMALL).color(p.muted))
                .on_press(|s: &mut State, tx: &mut Tx| s.close_dialog(tx)),
        )
}

/// A choice of how the keyboard works.
fn style_button(style: Style, label: &str, on: bool, p: &Pal) -> El {
    let b = row().key(format!("style/{label}")).role("button").label(label.to_owned()).focusable(true)
        .h(30.0).px(14.0).center_y().radius(8.0)
        .focus_ring(2.0, 2.0, p.accent.alpha(0.6))
        .child(text(label.to_owned()).font(ty::SMALL).color(if on { p.on_accent } else { p.text }))
        .on_press(move |s: &mut State, tx: &mut Tx| s.choose_style(style, tx));
    if on { b.fill(p.accent) } else { b.hover_fill(p.hover) }
}

fn help(style: Style, p: &Pal) -> El {
    let choices = row().padding(3.0).gap(2.0).radius(11.0).fill(p.field)
        .child(style_button(Style::Simple, "Simple", style == Style::Simple, p))
        .child(style_button(Style::Vim, "Vim", style == Style::Vim, p));
    let shortcuts = match style {
        Style::Vim => keys::SHORTCUTS,
        Style::Simple => keys::SIMPLE_SHORTCUTS,
    };
    let mut groups = row().w_full().gap(28.0).items_start();
    let mut left = col().grow(1.0).shrink().gap(14.0);
    let mut right = col().grow(1.0).shrink().gap(14.0);
    // Each group goes in the shorter column.
    let (mut left_n, mut right_n) = (0, 0);
    for (group, items) in shortcuts {
        let mut list = col().w_full().gap(2.0).child(text(*group).font(ty::BADGE).color(p.accent).pb(4.0));
        for (k, what) in *items {
            list = list.child(
                row().w_full().h(28.0).gap(12.0).center_y()
                    .child(text(*what).font(ty::PREVIEW).color(p.text).grow(1.0).shrink().truncate())
                    .child(kbd(k, p)),
            );
        }
        if left_n <= right_n {
            left = left.child(list);
            left_n += items.len();
        } else {
            right = right.child(list);
            right_n += items.len();
        }
    }
    groups = groups.child(left).child(right);
    col().key("help-sheet")
        .w(720.0)
        .max_h_frac(0.96)
        .child(title_with("Shortcuts", choices, p))
        .child(col().key("help-scroll").w_full().shrink().min_h(0.0).scroll(rune::ScrollSpec::default()).scroll_edge_fade(12.0).child(groups))
        .child(el().w_full().h(1.0).fill(p.line))
        .child(
            row().w_full().justify_end()
                .child(
                    button("logout", "Log out", None, Btn::Secondary, p)
                        .on_press(|s: &mut State, tx: &mut Tx| s.logout(tx)),
                ),
        )
}

/// The key shown on a button, where letters press buttons.
fn hint(style: Style, key: &str) -> Option<&str> {
    (style == Style::Vim).then_some(key)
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

fn confirm(c: &Confirm, sensor: bool, style: Style, p: &Pal) -> El {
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
                .child(button("yes", label, hint(style, "y"), Btn::Danger, p).on_press(|s: &mut State, tx: &mut Tx| s.confirm(tx))),
        )
}

fn delete_msg(idx: usize, everyone: bool, style: Style, p: &Pal) -> El {
    let mut actions = row().w_full().gap(14.0).justify_end()
        .child(button("no", "Cancel", None, Btn::Secondary, p).on_press(|s: &mut State, tx: &mut Tx| s.close_dialog(tx)))
        .child(button("me", "Delete for me", hint(style, "m"), Btn::Danger, p).on_press(move |s: &mut State, tx: &mut Tx| s.delete_msg(idx, false, tx)));
    if everyone {
        actions = actions.child(
            button("all", "Delete for everyone", hint(style, "s"), Btn::Danger, p).on_press(move |s: &mut State, tx: &mut Tx| s.delete_msg(idx, true, tx)),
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
