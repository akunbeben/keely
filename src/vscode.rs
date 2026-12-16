//! VS Code colour themes as palettes. A theme colours an editor, so what a chat needs is picked
//! from what its window parts use, and fixed where it would be hard to read here.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use rune::Color;
use serde::{Deserialize, Serialize};

use crate::theme::{Pal, pal};

/// A theme as the bridge reads it from an extension or a file.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub colors: BTreeMap<String, String>,
}

/// Contrast that text needs, and that icons, badges and large marks need (WCAG AA).
const TEXT: f32 = 4.5;
const MARK: f32 = 3.0;

impl Theme {
    /// The first of `keys` the theme sets to a visible colour, as it looks over `under`.
    fn first(&self, keys: &[&str], under: Color) -> Option<Color> {
        keys.iter().filter_map(|k| parse(self.colors.get(*k)?)).find(|c| c.a > 0.0).map(|c| over(c, under))
    }

    pub fn palette(&self) -> Pal {
        let base = pal(self.dark);
        let panel = self.first(&["editor.background", "sideBar.background"], base.panel).unwrap_or(base.panel);
        // The background says it best: some themes are labelled wrong, or not at all.
        let dark = panel.luminance() < 0.18;
        let base = pal(dark);
        // One text colour serves every part, so a dark sidebar beside a light editor can't stay.
        let near = |c: &Color| contrast(*c, panel) < 1.7;
        let sidebar = self.first(&["sideBar.background", "activityBar.background"], panel).filter(near).unwrap_or(panel);
        let header = self.first(&["editorGroupHeader.tabsBackground", "titleBar.activeBackground"], panel).filter(near).unwrap_or(sidebar);
        let text = self.first(&["editor.foreground", "foreground", "sideBar.foreground"], panel).unwrap_or(base.text);
        // Text shows on all three, and the hardest one decides.
        let text = [panel, sidebar, header].into_iter().fold(text, |t, bg| readable(t, bg, TEXT));
        let quiet = |t: f32, least: f32| [panel, sidebar, header].into_iter().fold(blend(text, panel, t), |c, bg| toward(c, text, bg, least));

        let accent = self
            .first(&["activityBarBadge.background", "button.background", "textLink.foreground", "focusBorder"], sidebar)
            .unwrap_or(base.accent);
        let accent = [panel, sidebar, header].into_iter().fold(accent, |a, bg| toward(a, text, bg, MARK));
        let on_accent = self.first(&["activityBarBadge.foreground", "button.foreground"], accent).unwrap_or(Color::WHITE);

        let bubble_in = blend(panel, text, if dark { 0.09 } else { 0.05 });
        // A sent message is tinted with the accent as far as its text stays readable.
        let bubble_out = [0.34, 0.26, 0.18, 0.1].into_iter().map(|t| blend(panel, accent, t)).find(|c| contrast(text, *c) >= TEXT).unwrap_or(bubble_in);
        let bubble_text = readable(readable(text, bubble_in, TEXT), bubble_out, TEXT);
        let link = self.first(&["textLink.foreground", "editorInfo.foreground"], panel).unwrap_or(accent);
        let link = [bubble_in, bubble_out, header].into_iter().fold(link, |c, bg| toward(c, text, bg, MARK));
        let danger = self.first(&["errorForeground", "editorError.foreground", "list.errorForeground"], panel).unwrap_or(base.danger);
        let danger = [panel, sidebar, header].into_iter().fold(danger, |c, bg| toward(c, text, bg, MARK));

        let field = self.first(&["input.background"], header).filter(|f| [sidebar, header].iter().all(|bg| contrast(*f, *bg) > 1.06));
        let mut out = Pal {
            dark,
            key: 0,
            bg: panel,
            sidebar,
            panel,
            header,
            line: text.alpha(if dark { 0.1 } else { 0.12 }),
            field: field.filter(|f| contrast(text, *f) >= TEXT).or_else(|| [0.08, 0.04].into_iter().map(|t| blend(header, text, t)).find(|f| contrast(text, *f) >= TEXT)).unwrap_or(header),
            hover: text.alpha(0.06),
            selected: accent.alpha(0.18),
            text,
            muted: quiet(0.35, TEXT),
            faint: quiet(0.5, MARK),
            accent,
            on_accent: readable(on_accent, accent, TEXT),
            bubble_in,
            bubble_out,
            bubble_text,
            tick_read: link,
            danger,
            chip: bubble_in,
            scrim: base.scrim,
            shadow: base.shadow,
            toast: if dark { blend(panel, text, 0.16) } else { base.toast },
            mark_ink: readable(accent, Color::WHITE, MARK),
        };
        out.key = self.key();
        out
    }

    /// Tells this theme's drawings from another's. 0 and 1 are the built-in palettes'.
    fn key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        (&self.id, &self.colors).hash(&mut h);
        h.finish().max(2)
    }
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
fn parse(s: &str) -> Option<Color> {
    let s = s.trim();
    if s.len() == 5 && s.is_ascii() {
        let long: String = s[1..].chars().flat_map(|c| [c, c]).collect();
        return rune::hex(&format!("#{long}"));
    }
    rune::hex(s)
}

/// `c` drawn over an opaque `under`.
fn over(c: Color, under: Color) -> Color {
    under.mix(c.alpha(1.0), c.a)
}

/// `t` of the way from `a` to `b`, in steps that look even.
fn blend(a: Color, b: Color, t: f32) -> Color {
    let (a, b) = (a.to_oklab(), b.to_oklab());
    Color::from_oklab(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
}

/// How far two colours stand apart, 1 to 21 (WCAG).
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `c` moved toward `strong` until it stands `least` apart from `bg`.
fn toward(c: Color, strong: Color, bg: Color, least: f32) -> Color {
    (0..=10).map(|i| blend(c, strong, i as f32 / 10.0)).find(|c| contrast(*c, bg) >= least).unwrap_or(strong)
}

/// `c` moved toward black or white, whichever reads better on `bg`, until it stands out.
pub fn readable(c: Color, bg: Color, least: f32) -> Color {
    let end = if contrast(Color::WHITE, bg) > contrast(Color::BLACK, bg) { Color::WHITE } else { Color::BLACK };
    toward(c, end, bg, least)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(colors: &[(&str, &str)]) -> Theme {
        Theme { id: "t".into(), colors: colors.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() }
    }

    /// What must stay readable whatever a theme says.
    fn check(name: &str, p: &Pal) {
        let pairs = [
            ("text on panel", p.text, p.panel, TEXT),
            ("text on sidebar", p.text, p.sidebar, TEXT),
            ("text on header", p.text, p.header, TEXT),
            ("text on field", p.text, p.field, TEXT),
            ("muted on sidebar", p.muted, p.sidebar, TEXT),
            ("faint on header", p.faint, p.header, MARK),
            ("accent on sidebar", p.accent, p.sidebar, MARK),
            ("on accent", p.on_accent, p.accent, TEXT),
            ("received", p.bubble_text, p.bubble_in, TEXT),
            ("sent", p.bubble_text, p.bubble_out, TEXT),
            ("link in sent", p.tick_read, p.bubble_out, MARK),
            ("danger", p.danger, p.sidebar, MARK),
        ];
        for (what, fg, bg, least) in pairs {
            assert!(contrast(fg, bg) >= least - 0.01, "{name}: {what} is {:.2}, {} on {}", contrast(fg, bg), fg.hex(), bg.hex());
        }
    }

    #[test]
    fn takes_the_themes_colours() {
        // Dracula's.
        let p = theme(&[("editor.background", "#282A36"), ("sideBar.background", "#21222C"), ("editor.foreground", "#F8F8F2"), ("activityBarBadge.background", "#FF79C6")]).palette();
        assert!(p.dark);
        assert_eq!((p.panel.hex(), p.sidebar.hex(), p.text.hex(), p.accent.hex()), ("#282a36ff".into(), "#21222cff".into(), "#f8f8f2ff".into(), "#ff79c6ff".into()));
        check("dracula", &p);
    }

    #[test]
    fn stays_readable_with_any_colours() {
        let cases: &[&[(&str, &str)]] = &[
            &[],
            &[("editor.background", "#fff")],
            &[("editor.background", "#808080"), ("editor.foreground", "#818181")],
            &[("editor.background", "#000"), ("foreground", "#0000"), ("activityBarBadge.background", "#010101")],
            &[("editor.background", "#fffffe"), ("editor.foreground", "#ffffff"), ("errorForeground", "#fefefe"), ("textLink.foreground", "#ffff00")],
            &[("editor.background", "#ffffff"), ("sideBar.background", "#24292e"), ("editor.foreground", "#24292e")],
            &[("editor.background", "red"), ("foreground", "#12"), ("button.background", "#ffff00")],
        ];
        for (i, c) in cases.iter().enumerate() {
            check(&format!("case {i}"), &theme(c).palette());
        }
    }

    #[test]
    fn the_background_decides_light_or_dark() {
        assert!(!Theme { dark: true, ..theme(&[("editor.background", "#fafafa")]) }.palette().dark);
        assert!(theme(&[("editor.background", "#101010")]).palette().dark);
        assert!(Theme { dark: true, ..theme(&[("foreground", "#eee")]) }.palette().dark);
    }

    #[test]
    fn reads_every_hex_form_and_layers_see_through_ones() {
        assert_eq!(parse("#abcd").unwrap().hex(), "#aabbccdd");
        assert_eq!(parse(" #ABC ").unwrap().hex(), "#aabbccff");
        assert!(parse("#é12").is_none() && parse("").is_none() && parse("blue").is_none());
        assert_eq!(over(Color::WHITE.alpha(0.0), Color::BLACK).hex(), "#000000ff");
    }

    /// Real themes, from a file `KEELY_THEMES` names.
    #[test]
    fn real_themes_stay_readable() {
        let Some(path) = std::env::var_os("KEELY_THEMES") else { return };
        let all: Vec<Theme> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(!all.is_empty());
        all.iter().for_each(|t| check(&t.id, &t.palette()));
    }
}
