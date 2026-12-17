//! Help, in a sheet over the window: the keyboard style, every shortcut, and logging out. It is
//! the one dialog the app has.

use rune::{El, ScrollSpec, Tx, col, el, row, spacer, text};

use crate::ask::{Ask, What};
use crate::simple::Style;
use crate::theme::{Pal, ty};
use crate::ui::{Btn, button, kbd};
use crate::{State, keys};

/// How far `j` and `k` scroll the list.
const STEP: f32 = 54.0;

impl State {
    pub fn toggle_help(&mut self, tx: &mut Tx) {
        self.help_view = !self.help_view;
        self.help_y = 0.0;
        self.pending.clear();
        if self.help_view {
            tx.blur();
        } else {
            // A question asked in the sheet goes with it.
            self.ask.take_if(|a| a.what == What::LogOut);
            self.rest(self.pane, tx);
        }
        tx.instant();
    }

    pub fn help_scroll(&mut self, rows: isize, tx: &mut Tx) {
        self.help_y = (self.help_y + rows as f32 * STEP).max(0.0);
        tx.scroll_to_y("help-scroll", self.help_y);
    }

    pub fn ask_logout(&mut self, tx: &mut Tx) {
        self.ask(Ask { what: What::LogOut, jid: String::new(), id: String::new(), name: String::new(), in_chat: false, more: Vec::new() }, tx);
    }
}

/// A choice of how the keyboard works.
fn style_button(style: Style, label: &str, on: bool, p: &Pal) -> El {
    let b = row().key(format!("style/{label}")).role("button").label(label.to_owned()).focusable(true)
        .h(28.0).px(14.0).center_y().radius(8.0)
        .focus_ring(2.0, 2.0, p.accent.alpha(0.6))
        .child(text(label.to_owned()).font(ty::SMALL).color(if on { p.on_accent } else { p.text }))
        .on_press(move |s: &mut State, tx: &mut Tx| s.choose_style(style, tx));
    if on { b.fill(p.accent) } else { b.hover_fill(p.hover) }
}

/// The sheet, over a scrim that closes it.
pub fn view(s: &State, p: &Pal) -> El {
    let choices = row().padding(3.0).gap(2.0).radius(11.0).fill(p.field)
        .child(style_button(Style::Simple, "Simple", s.style == Style::Simple, p))
        .child(style_button(Style::Vim, "Vim", s.style == Style::Vim, p));
    let shortcuts = match s.style {
        Style::Vim => keys::SHORTCUTS,
        Style::Simple => keys::SIMPLE_SHORTCUTS,
    };
    // Each group goes in the shortest column.
    let mut cols = [(col().grow(1.0).shrink().gap(16.0), 0usize), (col().grow(1.0).shrink().gap(16.0), 0), (col().grow(1.0).shrink().gap(16.0), 0)];
    for (group, items) in shortcuts {
        let mut list = col().w_full().gap(2.0).child(text(*group).font(ty::BADGE).color(p.accent).pb(4.0));
        for (k, what) in *items {
            list = list.child(
                row().w_full().min_h(27.0).gap(12.0).center_y()
                    .child(text(*what).font(ty::PREVIEW).color(p.text).grow(1.0).shrink().truncate())
                    .child(kbd(k, p)),
            );
        }
        let i = (0..cols.len()).min_by_key(|&i| cols[i].1).unwrap_or(0);
        let (c, n) = std::mem::replace(&mut cols[i], (el(), 0));
        cols[i] = (c.child(list), n + items.len() + 1);
    }
    let [a, b, c] = cols;
    let groups = row().w_full().gap(28.0).items_start().child(a.0).child(b.0).child(c.0);
    let close = el().key("close").role("button").label("Close").size(28.0, 28.0).radius(14.0).center().hover_fill(p.hover)
        .child(text("✕").font(ty::SMALL).color(p.muted))
        .on_press(|s: &mut State, tx: &mut Tx| s.toggle_help(tx));
    let head = row().w_full().gap(16.0).center_y()
        .child(text("Shortcuts").font(ty::H2).color(p.text).role("heading"))
        .child(spacer())
        .child(choices)
        .child(close);
    // Logging out asks in the button's place.
    let foot = row().w_full().justify_end().child(match s.ask.as_ref().filter(|a| a.what == What::LogOut) {
        Some(a) => crate::ask::buttons(a, !s.style.is_simple(), p),
        None => button("logout", "Log out", None, Btn::Secondary, p).on_press(|s: &mut State, tx: &mut Tx| s.ask_logout(tx)),
    });
    let card = col().key("help-sheet").role("dialog").label("Shortcuts")
        .w(980.0).max_w_frac(0.94).max_h_frac(0.92).padding(24.0).gap(16.0).radius(18.0)
        .fill(p.sidebar).border(1.0, p.line).shadow(20.0, 50.0, p.shadow)
        .modal_tx(true, State::toggle_help)
        .on_escape(State::toggle_help)
        .transition(rune::Transition::scale(0.96))
        .child(head)
        .child(col().key("help-scroll").w_full().shrink().min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(12.0).child(groups))
        .child(el().w_full().h(1.0).fill(p.line))
        .child(foot);
    el().key("scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().fill(p.scrim).child(card)
}
