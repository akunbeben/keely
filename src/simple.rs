//! How the keyboard works, and what keys do in the Simple style, for people who mostly use the
//! mouse. Only decisions: `keys` carries them out.

use rune::{Key, KeyEvent};

/// How the keyboard works: Vim keys, or like any other chat app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Vim,
    Simple,
}

impl Style {
    pub fn is_simple(self) -> bool {
        self == Style::Simple
    }

    /// A tooltip, with the Vim `keys` that do the same where they work.
    pub fn tip(self, label: &str, keys: &str) -> String {
        match self {
            Style::Vim => format!("{label} ({keys})"),
            Style::Simple => label.to_owned(),
        }
    }
}

/// The text field that has focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Search,
    Composer,
    /// The search of the theme list.
    Themes,
    /// The send time of the schedule picker.
    When,
}

/// What's on screen, as far as a key needs to know.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ctx {
    pub field: Option<Field>,
    /// Something that isn't a text field has focus, such as a button.
    pub control: bool,
    /// The chat side was used last, not the list.
    pub in_chat: bool,
    pub chat_open: bool,
    /// A message waits for a chat to forward it to.
    pub forwarding: bool,
    /// The search holds text.
    pub searching: bool,
    /// The composer holds a reply, edit, forward, files or a schedule that Escape drops.
    pub composing: bool,
    /// The list shows the archive or the scheduled messages.
    pub in_view: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Leave the key to whatever has focus.
    Pass,
    /// Type `text` into `field`, which takes focus.
    Type(Field, String),
    /// Move the selection by this many rows.
    Move(isize),
    /// Open what's selected.
    Open,
    Back(Back),
}

/// What Escape undoes: the innermost thing open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    Schedule,
    Forward,
    ClearSearch,
    LeaveSearch,
    Compose,
    View,
    Chat,
    Nothing,
}

const PAGE: isize = 10;

/// What a key does with no dialog or photo open.
pub fn decide(c: &Ctx, ev: &KeyEvent) -> Act {
    if ev.key == Key::Escape {
        return Act::Back(back(c));
    }
    // A field keeps its own keys. A search also moves through and opens its results.
    if c.field.is_some_and(|f| !matches!(f, Field::Search | Field::Themes)) {
        return Act::Pass;
    }
    match &ev.key {
        Key::Up => Act::Move(-1),
        Key::Down => Act::Move(1),
        Key::PageUp => Act::Move(-PAGE),
        Key::PageDown => Act::Move(PAGE),
        // The theme search finds on Enter, before there is a result to open.
        Key::Enter if !c.control && c.field != Some(Field::Themes) => Act::Open,
        Key::Text(t) if c.field.is_none() && !ev.mods.cmd && !ev.mods.ctrl && !t.trim().is_empty() => {
            let field = if c.chat_open && !c.forwarding { Field::Composer } else { Field::Search };
            Act::Type(field, t.clone())
        }
        _ => Act::Pass,
    }
}

fn back(c: &Ctx) -> Back {
    let in_chat = c.chat_open && (c.field == Some(Field::Composer) || (c.field.is_none() && c.in_chat));
    match c.field {
        Some(Field::When) => Back::Schedule,
        Some(Field::Themes) => Back::View,
        _ if c.forwarding => Back::Forward,
        _ if c.searching && !in_chat => Back::ClearSearch,
        Some(Field::Search) => Back::LeaveSearch,
        _ if c.composing => Back::Compose,
        _ if c.in_view && !in_chat => Back::View,
        _ if c.chat_open => Back::Chat,
        _ => Back::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn key(key: Key) -> KeyEvent {
        KeyEvent { key, mods: Mods::NONE }
    }

    fn text(t: &str) -> KeyEvent {
        key(Key::Text(t.into()))
    }

    #[test]
    fn letters_type_and_never_run_commands() {
        let open = Ctx { chat_open: true, ..Default::default() };
        for l in ["s", "d", "j", "?", "/", "é"] {
            assert_eq!(decide(&open, &text(l)), Act::Type(Field::Composer, l.into()));
            assert_eq!(decide(&Ctx::default(), &text(l)), Act::Type(Field::Search, l.into()));
        }
        assert_eq!(decide(&Ctx { forwarding: true, ..open }, &text("a")), Act::Type(Field::Search, "a".into()));
        // A focused field types by itself, and shortcuts and Space belong to the system and buttons.
        assert_eq!(decide(&Ctx { field: Some(Field::Composer), ..open }, &text("a")), Act::Pass);
        assert_eq!(decide(&open, &text(" ")), Act::Pass);
        let chord = KeyEvent { key: Key::Text("a".into()), mods: Mods { cmd: true, ..Mods::NONE } };
        assert_eq!(decide(&open, &chord), Act::Pass);
    }

    #[test]
    fn arrows_and_enter_use_the_list() {
        let search = Ctx { field: Some(Field::Search), ..Default::default() };
        for c in [Ctx::default(), search] {
            assert_eq!(decide(&c, &key(Key::Down)), Act::Move(1));
            assert_eq!(decide(&c, &key(Key::Enter)), Act::Open);
        }
        assert_eq!(decide(&Ctx { control: true, ..Default::default() }, &key(Key::Enter)), Act::Pass, "Enter presses a focused button");
        assert_eq!(decide(&Ctx { field: Some(Field::Composer), ..Default::default() }, &key(Key::Enter)), Act::Pass, "Enter sends");
    }

    #[test]
    fn escape_undoes_the_innermost_thing() {
        let esc = |c: Ctx| match decide(&c, &key(Key::Escape)) {
            Act::Back(b) => b,
            a => panic!("{a:?}"),
        };
        let chat = Ctx { field: Some(Field::Composer), in_chat: true, chat_open: true, ..Default::default() };
        assert_eq!(esc(Ctx { field: Some(Field::When), composing: true, ..chat }), Back::Schedule);
        assert_eq!(esc(Ctx { composing: true, ..chat }), Back::Compose);
        assert_eq!(esc(Ctx { in_view: true, searching: true, ..chat }), Back::Chat, "the list is left alone while typing");
        let search = Ctx { field: Some(Field::Search), in_chat: false, ..chat };
        assert_eq!(esc(Ctx { forwarding: true, searching: true, ..search }), Back::Forward);
        assert_eq!(esc(Ctx { searching: true, ..search }), Back::ClearSearch);
        assert_eq!(esc(search), Back::LeaveSearch);
        assert_eq!(esc(Ctx { in_view: true, ..Default::default() }), Back::View);
        assert_eq!(esc(Ctx::default()), Back::Nothing);
    }

    #[test]
    fn the_theme_search_moves_finds_and_leaves() {
        let c = Ctx { field: Some(Field::Themes), in_view: true, chat_open: true, ..Default::default() };
        assert_eq!(decide(&c, &key(Key::Down)), Act::Move(1));
        assert_eq!(decide(&c, &key(Key::Enter)), Act::Pass);
        assert_eq!(decide(&c, &key(Key::Escape)), Act::Back(Back::View));
    }

    #[test]
    fn tips_name_keys_only_where_they_work() {
        assert_eq!(Style::Vim.tip("New chat", "c"), "New chat (c)");
        assert_eq!(Style::Simple.tip("New chat", "c"), "New chat");
    }
}
