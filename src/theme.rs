//! Colours and type. Views read them from `Pal`: the app's own, one per appearance, or a
//! VS Code theme's.

use rune::color::oklch;
use rune::tok::TextStyle;
use rune::Color;

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    /// Differs between palettes, to redraw what was drawn with another.
    pub key: u64,
    pub bg: Color,
    pub sidebar: Color,
    pub panel: Color,
    pub header: Color,
    pub line: Color,
    pub field: Color,
    pub hover: Color,
    pub selected: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub bubble_in: Color,
    pub bubble_out: Color,
    pub bubble_text: Color,
    pub tick_read: Color,
    pub danger: Color,
    pub chip: Color,
    pub scrim: Color,
    pub shadow: Color,
    /// Behind a toast.
    pub toast: Color,
    /// The prompt in the app's mark, on white.
    pub mark_ink: Color,
}

pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            dark,
            key: dark as u64,
            bg: Color::srgb(0x0b1014),
            sidebar: Color::srgb(0x10171c),
            panel: Color::srgb(0x0c1317),
            header: Color::srgb(0x141d23),
            line: Color::srgba(0xffffff12),
            field: Color::srgb(0x1b252c),
            hover: Color::srgba(0xffffff0b),
            selected: Color::srgba(0x21c06324),
            text: Color::srgb(0xe9edef),
            muted: Color::srgb(0x8b9aa3),
            faint: Color::srgb(0x5d6b74),
            accent: Color::srgb(0x21c063),
            on_accent: Color::srgb(0x07140d),
            bubble_in: Color::srgb(0x1c272e),
            bubble_out: Color::srgb(0x0f4f43),
            bubble_text: Color::srgb(0xe9edef),
            tick_read: Color::srgb(0x53bdeb),
            danger: Color::srgb(0xf15c6d),
            chip: Color::srgb(0x18232a),
            scrim: Color::srgba(0x000000a0),
            shadow: Color::srgba(0x00000080),
            toast: Color::srgb(0x26333b),
            mark_ink: Color::srgb(0x0c8a52),
        }
    } else {
        Pal {
            dark,
            key: dark as u64,
            bg: Color::srgb(0xeef1ef),
            sidebar: Color::srgb(0xffffff),
            panel: Color::srgb(0xf5f2ec),
            header: Color::srgb(0xfbfbfa),
            line: Color::srgba(0x0b141a14),
            field: Color::srgb(0xf0f2f3),
            hover: Color::srgba(0x0b141a08),
            selected: Color::srgba(0x1daa6120),
            text: Color::srgb(0x111b21),
            muted: Color::srgb(0x667781),
            faint: Color::srgb(0x98a4ab),
            accent: Color::srgb(0x1daa61),
            on_accent: Color::srgb(0xffffff),
            bubble_in: Color::srgb(0xffffff),
            bubble_out: Color::srgb(0xd9fdd3),
            bubble_text: Color::srgb(0x111b21),
            tick_read: Color::srgb(0x34a7e0),
            danger: Color::srgb(0xd9364a),
            chip: Color::srgb(0xffffff),
            scrim: Color::srgba(0x0b141a66),
            shadow: Color::srgba(0x0b141a26),
            toast: Color::srgb(0x1f2c33),
            mark_ink: Color::srgb(0x0c8a52),
        }
    }
}

/// A steady colour per contact, for the initials avatar.
pub fn avatar(seed: &str, dark: bool) -> (Color, Color) {
    let h = seed.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (h % 360) as f32;
    if dark {
        (oklch(0.42, 0.09, hue), oklch(0.93, 0.05, hue))
    } else {
        (oklch(0.88, 0.07, hue), oklch(0.38, 0.1, hue))
    }
}

pub mod ty {
    use super::TextStyle;
    pub const BRAND: TextStyle = TextStyle::new(19.0, 700.0).tracking(-0.3);
    pub const NAME: TextStyle = TextStyle::new(14.5, 600.0);
    pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(19.0);
    pub const MSG: TextStyle = TextStyle::new(14.5, 400.0).lh(20.0);
    pub const PREVIEW: TextStyle = TextStyle::new(13.0, 400.0);
    pub const META: TextStyle = TextStyle::new(11.5, 500.0).features("'tnum' 1");
    pub const SMALL: TextStyle = TextStyle::new(12.0, 500.0);
    pub const BADGE: TextStyle = TextStyle::new(11.0, 700.0).features("'tnum' 1");
    pub const KBD: TextStyle = TextStyle::new(11.5, 600.0);
    pub const TITLE: TextStyle = TextStyle::new(22.0, 700.0).tracking(-0.4);
    pub const H2: TextStyle = TextStyle::new(16.0, 650.0);
}
