//! VS Code themes in the app: the sidebar's list of them, and finding, adding and using one.
//! The bridge searches and downloads; `vscode` turns a theme into colours.

use std::path::PathBuf;

use rune::{Color, ColorScheme, El, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};
use serde::Deserialize;

use crate::bridge::Command;
use crate::theme::{Pal, pal, ty};
use crate::vscode::Theme;
use crate::{Pane, State, fmt, icons, settings};

/// A theme extension a search found.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub publisher: String,
}

/// What the bridge is doing for the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Busy {
    Search(String),
    /// An extension being installed, by id.
    Install(String),
    Import,
}

#[derive(Default)]
pub struct Themes {
    /// Newest first, each with its colours worked out once.
    installed: Vec<(Theme, Pal)>,
    /// The theme in use, by id; `None` for the app's own.
    pub active: Option<String>,
    /// The sidebar lists the themes instead of the chats.
    pub open: bool,
    pub query: TextEdit,
    /// What a search found, with its words. It shows instead of the installed themes.
    found: Option<(String, Vec<Found>)>,
    busy: Option<Busy>,
    pub cursor: usize,
}

/// A row of the list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    File,
    Default,
    Installed(usize),
    Found(usize),
}

impl Themes {
    fn rows(&self) -> Vec<Row> {
        match &self.found {
            Some((_, found)) => (0..found.len()).map(Row::Found).collect(),
            None => [Row::File, Row::Default].into_iter().chain((0..self.installed.len()).map(Row::Installed)).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.rows().len()
    }

    /// The colours of the theme in use, unless it's the app's own.
    pub fn palette(&self) -> Option<Pal> {
        let id = self.active.as_ref()?;
        self.installed.iter().find(|(t, _)| t.id == *id).map(|(_, p)| *p)
    }

    /// Adds themes before the others. One already there is replaced.
    fn add(&mut self, new: Vec<Theme>) {
        self.installed.retain(|(t, _)| new.iter().all(|n| n.id != t.id));
        self.installed.splice(0..0, new.into_iter().map(|t| {
            let p = t.palette();
            (t, p)
        }));
    }

    /// Back to the installed themes, with the cursor on the one in use.
    fn show_installed(&mut self) {
        self.query.clear();
        self.found = None;
        self.cursor = self.active.as_ref().and_then(|id| self.installed.iter().position(|(t, _)| t.id == *id)).map_or(1, |i| i + 2);
    }

    /// Whether some theme of extension `id` is installed.
    fn has(&self, id: &str) -> bool {
        self.installed.iter().any(|(t, _)| t.id.strip_prefix(id).is_some_and(|rest| rest.starts_with('/')))
    }

    /// A search's results, unless the list has moved on since.
    fn take_results(&mut self, query: String, items: Vec<Found>) {
        if self.busy == Some(Busy::Search(query.clone())) {
            self.busy = None;
            self.found = Some((query, items));
            self.cursor = 0;
        }
    }

    pub fn searching(&self) -> bool {
        self.found.is_some() || !self.query.text.is_empty()
    }
}

impl State {
    /// Loads the installed themes and uses the one chosen before.
    pub fn load_themes(&mut self, chosen: Option<String>, tx: &mut Tx) {
        let saved = self.themes_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        self.themes.add(serde_json::from_str(&saved).unwrap_or_default());
        self.themes.active = chosen;
        self.wear_theme(tx);
    }

    fn themes_file(&self) -> Option<PathBuf> {
        self.settings.as_ref().map(|s| s.with_file_name("themes.json"))
    }

    fn save_themes(&mut self, tx: &mut Tx) {
        let Some(file) = self.themes_file() else { return };
        let all: Vec<&Theme> = self.themes.installed.iter().map(|(t, _)| t).collect();
        let saved = serde_json::to_string(&all).map_err(std::io::Error::from).and_then(|body| settings::replace(&file, &body));
        if saved.is_err() {
            self.notify("Couldn't save the themes", tx);
        }
    }

    /// Matches the window's own parts, such as menus, to the theme.
    fn wear_theme(&mut self, tx: &mut Tx) {
        tx.set_color_scheme(match self.themes.palette() {
            Some(p) if p.dark => ColorScheme::Dark,
            Some(_) => ColorScheme::Light,
            None => ColorScheme::System,
        });
    }

    fn use_theme(&mut self, id: Option<String>, tx: &mut Tx) {
        self.themes.active = id;
        self.wear_theme(tx);
        self.save_settings(tx);
    }

    /// Switches the sidebar between the chats and the themes.
    pub fn toggle_themes(&mut self, tx: &mut Tx) {
        let open = !self.themes.open;
        self.sched_view = false;
        self.archived_view = false;
        self.close_shelf();
        self.themes.open = open;
        self.themes.show_installed();
        if open {
            self.normal(Pane::List, tx);
        } else {
            self.rest(Pane::Chat, tx);
        }
    }

    /// Escape in the list: first drops a search, then goes back to the chats.
    pub fn themes_back(&mut self, tx: &mut Tx) {
        if self.themes.searching() {
            self.themes.show_installed();
        } else {
            self.toggle_themes(tx);
        }
    }

    /// Enter in the search field: searches, or with those results there, adds the one selected.
    pub fn themes_enter(&mut self, tx: &mut Tx) {
        let query = self.themes.query.text.trim().to_owned();
        if query.is_empty() {
            self.themes.show_installed();
        } else if self.themes.found.as_ref().is_some_and(|(q, _)| *q == query) {
            self.themes_pick(self.themes.cursor, tx);
        } else if self.themes_start(Busy::Search(query.clone()), tx) {
            self.send_cmd(Command::ThemeSearch { text: query });
        }
    }

    /// Notes work the bridge starts. False when it can't start.
    fn themes_start(&mut self, busy: Busy, tx: &mut Tx) -> bool {
        if matches!(self.conn, crate::Conn::Down) {
            self.notify("Keely's bridge stopped. Restart the app", tx);
            return false;
        }
        // A new search may overtake an old one, but one thing is added at a time.
        if matches!(self.themes.busy, Some(Busy::Install(_) | Busy::Import)) {
            return false;
        }
        self.themes.busy = Some(busy);
        true
    }

    /// Uses, adds or opens what row `i` offers.
    pub fn themes_pick(&mut self, i: usize, tx: &mut Tx) {
        let Some(row) = self.themes.rows().get(i).copied() else { return };
        self.themes.cursor = i;
        match row {
            Row::Default => self.use_theme(None, tx),
            Row::Installed(k) => self.use_theme(Some(self.themes.installed[k].0.id.clone()), tx),
            Row::File => self.themes_file_dialog(tx),
            Row::Found(k) => {
                let Some(id) = self.themes.found.as_ref().map(|(_, f)| f[k].id.clone()) else { return };
                if self.themes_start(Busy::Install(id.clone()), tx) {
                    self.send_cmd(Command::ThemeInstall { id });
                }
            }
        }
    }

    fn themes_file_dialog(&mut self, tx: &mut Tx) {
        let options = rune::FileDialogOptions {
            title: "VS Code theme".into(),
            filters: vec![("VS Code theme".into(), vec!["vsix".into(), "json".into(), "jsonc".into()])],
            ..Default::default()
        };
        tx.open_files(options, |s: &mut State, result, tx: &mut Tx| {
            let Ok(Some(files)) = result else { return };
            let Some(file) = files.into_iter().next() else { return };
            if s.themes_start(Busy::Import, tx) {
                s.send_cmd(Command::ThemeImport { path: file.to_string_lossy().into_owned() });
            }
        });
    }

    /// Removes the theme in row `i`.
    pub fn themes_remove(&mut self, i: usize, tx: &mut Tx) {
        let Some(Row::Installed(k)) = self.themes.rows().get(i).copied() else { return };
        let (gone, _) = self.themes.installed.remove(k);
        self.themes.cursor = self.themes.cursor.min(self.themes.len() - 1);
        self.save_themes(tx);
        if self.themes.active.as_ref() == Some(&gone.id) {
            self.use_theme(None, tx);
        }
    }

    pub fn theme_results(&mut self, query: String, items: Vec<Found>) {
        self.themes.take_results(query, items);
    }

    /// The bridge read new themes. A lone one is used at once; of several, the user picks.
    pub fn themes_added(&mut self, new: Vec<Theme>, tx: &mut Tx) {
        self.themes.busy = None;
        let (n, first) = (new.len(), new.first().map(|t| t.id.clone()));
        self.themes.add(new);
        self.save_themes(tx);
        if n == 1 {
            self.use_theme(first, tx);
        }
        self.themes.show_installed();
        if n > 1 {
            self.themes.cursor = 2;
            self.notify(format!("{} added", fmt::count(n, "theme", "themes")), tx);
        }
    }

    pub fn theme_failed(&mut self, text: String, tx: &mut Tx) {
        self.themes.busy = None;
        self.notify(text, tx);
    }

    /// The bridge stopped: nothing it was doing will finish.
    pub fn themes_stopped(&mut self) {
        self.themes.busy = None;
    }

    /// The themes scene: these installed, the one named in use.
    pub fn scene_themes(&mut self, all: Vec<Theme>, active: Option<String>) {
        self.themes.add(all);
        self.themes.active = active;
        self.themes.show_installed();
    }

    /// The search scene.
    pub fn scene_found(&mut self, query: &str, found: Vec<Found>) {
        self.themes.query.replace_text(query);
        self.themes.busy = found.get(1).map(|f| Busy::Install(f.id.clone()));
        self.themes.found = Some((query.into(), found));
        self.themes.cursor = 0;
    }
}

/// The field above the list, in place of the chat search.
pub fn search(s: &State, p: &Pal) -> El {
    let field = text_input(&s.themes.query, ty::BODY)
        .key("theme-search")
        .label("Search themes")
        .placeholder("Search themes", p.faint)
        .color(p.text)
        .caret_color(p.accent)
        .grow(1.0)
        .shrink()
        .h(38.0)
        .align_y(rune::Align::Center)
        .on_edit(|s: &mut State| &mut s.themes.query)
        .on_submit(|s: &mut State, tx: &mut Tx| s.themes_enter(tx))
        .on_focus_change(|s: &mut State, on, _: &mut Tx| s.field_focus(Pane::List, on));
    row().w_full().px(12.0).pb(10.0).child(
        row().w_full().h(38.0).pl(12.0).pr(8.0).gap(8.0).center_y().radius(10.0).fill(p.field)
            .child(icons::search(p.faint))
            .child(field),
    )
}

pub fn list(s: &State, system_dark: bool, p: &Pal) -> El {
    let back = row().key("themes-back").role("button").label("Back to chats").w_full().h(44.0).px(14.0).gap(14.0).center_y().radius(10.0)
        .hover_fill(p.hover)
        .child(icons::palette(p.accent))
        .child(text("← Back to chats").font(ty::NAME).color(p.text))
        .on_press(|s: &mut State, tx: &mut Tx| s.toggle_themes(tx));
    let mut rows = col().key("theme-list").role("listbox").label("Themes").w_full().px(8.0).pb(8.0).gap(2.0).child(back);
    let note = |t: &str| row().w_full().justify_center().py(14.0).child(text(t.to_owned()).font(ty::PREVIEW).color(p.muted));
    match &s.themes.busy {
        Some(Busy::Search(_)) => rows = rows.child(note("Searching…")),
        Some(Busy::Import) => rows = rows.child(note("Adding…")),
        _ if s.themes.found.as_ref().is_some_and(|(_, f)| f.is_empty()) => rows = rows.child(note("No themes found")),
        _ => {}
    }
    for (i, r) in s.themes.rows().into_iter().enumerate() {
        rows = rows.child(line(s, i, r, system_dark, p));
    }
    col().key("theme-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(12.0).reveal_selected(true).child(rows)
}

fn line(s: &State, i: usize, r: Row, system_dark: bool, p: &Pal) -> El {
    let t = &s.themes;
    let cursor = s.pane == Pane::List && i == t.cursor;
    let (key, name, sub, art, on) = match r {
        Row::Default => ("theme/default".into(), "Default".to_owned(), None, swatch(&pal(system_dark), p), t.palette().is_none()),
        Row::Installed(k) => {
            let (th, colors) = &t.installed[k];
            (format!("theme/{}", th.id), th.name.clone(), None, swatch(colors, p), t.active.as_ref() == Some(&th.id))
        }
        Row::File => ("theme-file".into(), "Choose file…".to_owned(), None, tile(p).child(icons::doc(p.muted)), false),
        Row::Found(k) => {
            let f = &t.found.as_ref().expect("a found row").1[k];
            (format!("theme-found/{}", f.id), f.name.clone(), Some(f.publisher.clone()), tile(p).child(icons::palette(p.muted)), false)
        }
    };
    let state = match r {
        Row::Found(k) => {
            let id = &t.found.as_ref().expect("a found row").1[k].id;
            if t.busy == Some(Busy::Install(id.clone())) { Some(("Adding…", p.muted)) } else if t.has(id) { Some(("Added", p.accent)) } else { None }
        }
        _ if on => Some(("✓", p.accent)),
        _ => None,
    };
    let mut names = col().grow(1.0).shrink().gap(2.0).child(text(name.clone()).font(ty::NAME).color(p.text).truncate());
    if let Some(sub) = sub {
        names = names.child(text(sub).font(ty::PREVIEW).color(p.muted).truncate());
    }
    let mut out = row().key(key.clone()).role("option").label(name).focus_selected(cursor).w_full().h(56.0).px(10.0).gap(12.0).center_y().radius(12.0)
        .fill(if on { p.selected } else if cursor { p.hover } else { Color::TRANSPARENT })
        .hover_fill(if on { p.selected } else { p.hover })
        .hover_group()
        .child(art)
        .child(names);
    let removable = matches!(r, Row::Installed(_));
    if let Some((label, color)) = state {
        let mark = text(label).font(ty::SMALL).color(color);
        // The remove button takes its place under the pointer.
        out = out.child(if removable { mark.group_opacity(1.0, 0.0) } else { mark });
    }
    if removable {
        out = out.child(el().pin(None, Some(15.0), Some(6.0), None).child(
            el().key(format!("{key}/remove")).role("button").label("Remove theme").size(26.0, 26.0).radius(13.0).center().hover_fill(p.hover)
                .group_opacity(0.0, 1.0)
                .child(text("✕").font(ty::SMALL).color(p.muted))
                .on_press(move |s: &mut State, tx: &mut Tx| s.themes_remove(i, tx)),
        ));
    }
    if cursor {
        out = out.border(1.5, p.accent.alpha(0.7));
    }
    out.on_press(move |s: &mut State, tx: &mut Tx| s.themes_pick(i, tx))
}

fn tile(p: &Pal) -> El {
    el().size(44.0, 34.0).radius(8.0).center().fill(p.field)
}

/// A chat in a theme's colours, small.
fn swatch(c: &Pal, p: &Pal) -> El {
    let bubble = |w: f32, fill: Color| el().size(w, 8.0).radius(4.0).fill(fill);
    row().size(44.0, 34.0).radius(8.0).clip_rounded(8.0).fill(c.panel).border(1.0, p.line)
        .child(el().w(10.0).h_full().fill(c.sidebar))
        .child(
            col().grow(1.0).h_full().px(4.0).justify_center().gap(4.0)
                .child(bubble(17.0, c.bubble_in))
                .child(row().w_full().justify_end().child(bubble(17.0, c.accent))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(id: &str) -> Theme {
        Theme { id: id.into(), name: id.into(), dark: true, ..Default::default() }
    }

    fn ids(t: &Themes) -> Vec<&str> {
        t.installed.iter().map(|(t, _)| t.id.as_str()).collect()
    }

    #[test]
    fn adding_again_replaces() {
        let mut t = Themes::default();
        t.add(vec![theme("a.x/1"), theme("a.x/2")]);
        t.add(vec![theme("b.y/1")]);
        t.add(vec![theme("a.x/2")]);
        assert_eq!(ids(&t), ["a.x/2", "b.y/1", "a.x/1"]);
        assert!(t.has("a.x") && !t.has("a") && !t.has("c.z"));
        assert_eq!(t.rows(), [Row::File, Row::Default, Row::Installed(0), Row::Installed(1), Row::Installed(2)]);
    }

    #[test]
    fn a_theme_that_is_gone_gives_the_default() {
        let mut t = Themes { active: Some("a.x/1".into()), ..Default::default() };
        assert!(t.palette().is_none());
        t.add(vec![theme("a.x/1")]);
        assert!(t.palette().is_some());
    }

    #[test]
    fn late_results_are_dropped() {
        let hit = || vec![Found { id: "a.x".into(), name: "X".into(), publisher: "a".into() }];
        let mut t = Themes { busy: Some(Busy::Search("new".into())), ..Default::default() };
        t.take_results("old".into(), hit());
        assert!(t.found.is_none() && t.busy.is_some());
        t.take_results("new".into(), hit());
        assert_eq!((t.rows(), t.busy.is_none()), (vec![Row::Found(0)], true));
        t.show_installed();
        assert_eq!((t.rows(), t.cursor), (vec![Row::File, Row::Default], 1));
    }
}
