//! The screen before the account is linked: a QR code to scan from the phone.

use rune::{Cx, El, Tx, col, el, row, text};

use crate::theme::{Pal, ty};
use crate::ui::{BAR, Btn, button, qr_code};
use crate::{Conn, State};

const STEPS: [&str; 4] = [
    "Open WhatsApp on your phone",
    "Tap Menu ⋮ or Settings, then Linked devices",
    "Tap Link a device",
    "Point your phone at this code",
];

pub fn view(s: &State, _cx: &mut Cx<State>, p: &Pal) -> El {
    let mut steps = col().gap(14.0);
    for (i, step) in STEPS.iter().enumerate() {
        steps = steps.child(
            row().gap(12.0).center_y()
                .child(el().size(24.0, 24.0).radius(12.0).fill(p.accent.alpha(0.14)).center().child(text((i + 1).to_string()).font(ty::BADGE).color(p.accent)))
                .child(text(*step).font(ty::BODY).color(p.text).wrap().grow(1.0).shrink()),
        );
    }
    let info = col()
        .grow(1.0)
        .shrink()
        .gap(24.0)
        .child(text("Use WhatsApp on your desktop").font(ty::TITLE).color(p.text))
        .child(steps);

    let code = match &s.conn {
        Conn::Qr(code) => el().size(264.0, 264.0).padding(14.0).radius(14.0).fill(rune::Color::WHITE).child(qr_code(code, 236.0)),
        Conn::QrExpired => placeholder(p, "The QR code expired", Some("Reload")),
        Conn::Down => placeholder(p, "The WhatsApp service stopped. Reopen the app.", None),
        _ => placeholder(p, "Preparing the QR code…", None),
    };

    col()
        .key("login")
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(el().w_full().h(BAR).window_drag())
        .child(
            col().w_full().grow(1.0).center().pb(BAR).child(
                row()
                    .key("login-card")
                    .w(820.0)
                    .max_w_frac(0.92)
                    .padding(44.0)
                    .gap(44.0)
                    .center_y()
                    .radius(22.0)
                    .fill(p.sidebar)
                    .border(1.0, p.line)
                    .shadow(18.0, 48.0, p.shadow.alpha(0.5))
                    .child(info)
                    .child(code),
            ),
        )
}

fn placeholder(p: &Pal, msg: &str, action: Option<&str>) -> El {
    let mut box_ = col()
        .size(264.0, 264.0)
        .padding(24.0)
        .gap(14.0)
        .center()
        .radius(14.0)
        .fill(p.field)
        .border(1.0, p.line)
        .child(text(msg.to_owned()).font(ty::BODY).color(p.muted).wrap().align(rune::Align::Center));
    if let Some(label) = action {
        box_ = box_
            .child(button("relink", label, None, Btn::Primary, p).autofocus().on_press(|s: &mut State, _: &mut Tx| s.relink()));
    }
    box_
}
