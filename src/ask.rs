//! A question that waits for a yes before something that can't be taken back. It shows inside
//! what it's about: the chat's row, under the message, in the scheduled message's row.
//! Only decisions here: `State::answer` carries them out.

use rune::{El, Tx, row, text};

use crate::theme::{Pal, ty};
use crate::ui::kbd_on;
use crate::{State, format};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    DeleteChat,
    ClearChat,
    /// `everyone`: it can still be deleted for everyone.
    DeleteMsg { everyone: bool },
    DeleteSched,
    SendNow,
    LogOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub what: What,
    /// The chat it's about.
    pub jid: String,
    /// The message or scheduled message it's about.
    pub id: String,
    /// More messages it's about, when several were picked.
    pub more: Vec<String>,
    /// The chat's name, for the question.
    pub name: String,
    /// Asked from the open chat, so it shows above the composer.
    pub in_chat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    ForMe,
    ForEveryone,
    No,
}

/// What can be answered: the key, the button's label and what it means. Enter is never a yes,
/// since it also opens what's under the cursor.
pub fn choices(what: &What) -> &'static [(char, &'static str, Answer)] {
    match what {
        What::DeleteChat => &[('y', "Delete", Answer::Yes)],
        What::ClearChat => &[('y', "Clear", Answer::Yes)],
        What::DeleteMsg { everyone: true } => &[('m', "For me", Answer::ForMe), ('e', "For everyone", Answer::ForEveryone)],
        What::DeleteMsg { everyone: false } => &[('m', "For me", Answer::ForMe)],
        What::DeleteSched => &[('y', "Delete", Answer::Yes)],
        What::SendNow => &[('y', "Send", Answer::Yes)],
        What::LogOut => &[('y', "Log out", Answer::Yes)],
    }
}

/// What a typed key answers. `None` leaves the question open.
pub fn answer(what: &What, key: char) -> Option<Answer> {
    if matches!(key, 'n' | 'q') {
        return Some(Answer::No);
    }
    choices(what).iter().find(|(k, ..)| *k == key).map(|(.., a)| *a)
}

pub fn title(a: &Ask, sensor: bool) -> String {
    let name = format::name(&a.name, sensor);
    match a.what {
        What::DeleteChat => format!("Delete chat with {name}?"),
        What::ClearChat => format!("Clear chat with {name}?"),
        What::DeleteMsg { .. } => "Delete message?".into(),
        What::DeleteSched => "Delete this scheduled message?".into(),
        What::SendNow => format!("Send to {name} now?"),
        What::LogOut => "Log out of this device?".into(),
    }
}

/// The short question that sits before the answers.
pub fn label(what: &What) -> &'static str {
    match what {
        What::DeleteChat => "Delete chat?",
        What::ClearChat => "Clear chat?",
        What::DeleteMsg { .. } => "Delete",
        What::DeleteSched => "Delete?",
        What::SendNow => "Send now?",
        What::LogOut => "Log out?",
    }
}

/// A number that differs for each kind of question, for views that redraw on a change.
pub fn code(a: Option<&Ask>) -> u8 {
    match a.map(|a| &a.what) {
        None => 0,
        Some(What::DeleteChat) => 1,
        Some(What::ClearChat) => 2,
        Some(What::DeleteMsg { everyone: false }) => 3,
        Some(What::DeleteMsg { everyone: true }) => 4,
        Some(What::DeleteSched) => 5,
        Some(What::SendNow) => 6,
        Some(What::LogOut) => 7,
    }
}

fn pill(key: String, label: &str, hint: Option<&str>, danger: bool, p: &Pal) -> El {
    let (fill, fg) = if danger { (p.danger, rune::Color::WHITE) } else { (p.text.alpha(0.1), p.text) };
    let mut b = row().key(key).role("button").label(label.to_owned()).focusable(true).h(26.0).pl(10.0).pr(if hint.is_some() { 6.0 } else { 10.0 }).gap(6.0).center_y().radius(8.0)
        .fill(fill).press_scale(0.97)
        .focus_ring(2.0, 2.0, p.danger.alpha(0.6))
        .child(text(label.to_owned()).font(ty::SMALL).color(fg).nowrap());
    if let Some(h) = hint {
        b = b.child(kbd_on(h, fg));
    }
    b
}

/// The short question and its answers as small buttons. They sit inside what the question is
/// about: the chat's row, under the message, in the scheduled message's row.
pub fn buttons(a: &Ask, vim: bool, p: &Pal) -> El {
    let mut r = row().key("ask").role("alert").label(title(a, false)).gap(6.0).center_y()
        .child(text(label(&a.what)).font(ty::SMALL).color(p.danger).truncate().shrink());
    for (key, label, ans) in choices(&a.what) {
        let (key, ans) = (*key, *ans);
        let hint = key.to_string();
        r = r.child(pill(format!("ask/{key}"), label, vim.then_some(hint.as_str()), true, p).on_press(move |s: &mut State, tx: &mut Tx| s.answer(ans, tx)));
    }
    r.child(pill("ask/n".into(), "Cancel", vim.then_some("Esc"), false, p).on_press(|s: &mut State, tx: &mut Tx| s.answer(Answer::No, tx)))
}

impl State {
    /// The question about chat `jid` itself, which its row in the list shows.
    pub fn asking_chat(&self, jid: &str) -> Option<&Ask> {
        self.ask.as_ref().filter(|a| a.jid == jid && matches!(a.what, What::DeleteChat | What::ClearChat))
    }

    /// The question about message `id` of the open chat.
    pub fn asking_msg(&self, id: &str) -> Option<&Ask> {
        self.ask.as_ref().filter(|a| a.id == id && matches!(a.what, What::DeleteMsg { .. }))
    }

    /// The question about scheduled message `id`, asked in the open chat or in the sidebar.
    pub fn asking_sched(&self, id: &str, in_chat: bool) -> Option<&Ask> {
        self.ask.as_ref().filter(|a| a.id == id && a.in_chat == in_chat && matches!(a.what, What::DeleteSched | What::SendNow))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_keys_answer() {
        assert_eq!(answer(&What::DeleteChat, 'y'), Some(Answer::Yes));
        assert_eq!(answer(&What::DeleteChat, 'n'), Some(Answer::No));
        assert_eq!(answer(&What::DeleteChat, 's'), None);
        assert_eq!(answer(&What::DeleteMsg { everyone: false }, 'e'), None, "too old to delete for everyone");
        assert_eq!(answer(&What::DeleteMsg { everyone: true }, 'e'), Some(Answer::ForEveryone));
        assert_eq!(answer(&What::DeleteMsg { everyone: true }, 'y'), None, "a yes doesn't say for whom");
    }
}
