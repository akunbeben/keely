//! Small vector icons, drawn rather than taken from a font so they look the same everywhere.

use rune::{Color, El, LineCap, Shape, canvas};

use crate::bridge::{STATUS_DELIVERED, STATUS_FAILED, STATUS_PENDING, STATUS_READ};
use crate::theme::Pal;

fn icon(d: &str, size: f32, width: f32, color: Color) -> El {
    canvas(Shape::new().view_box(24.0, 24.0).stroke_svg(d, width, LineCap::Round, color)).size(size, size)
}

pub fn search(color: Color) -> El {
    icon("M10.5 4a6.5 6.5 0 1 1 0 13a6.5 6.5 0 1 1 0-13M15.5 15.5L20 20", 16.0, 2.2, color)
}

pub fn plus(color: Color) -> El {
    icon("M12 5v14M5 12h14", 18.0, 2.2, color)
}

pub fn chevron_down(color: Color) -> El {
    icon("M6 9.5l6 6l6-6", 16.0, 2.2, color)
}

pub fn palette(color: Color) -> El {
    icon("M12 3a9 9 0 1 0 0 18c1.2 0 1.9-.8 1.9-1.8c0-1.3-1.2-1.5-1.2-2.6c0-.9.7-1.6 1.7-1.6H17a4 4 0 0 0 4-4c0-4.4-4-8-9-8M7.6 12.2v.1M9.4 8v.1M14 7.3v.1M17 10.3v.1", 19.0, 1.8, color)
}

pub fn help(color: Color) -> El {
    icon("M12 3a9 9 0 1 1 0 18a9 9 0 1 1 0-18M9.6 9.6a2.5 2.5 0 1 1 3.6 2.3c-.8.4-1.2.9-1.2 1.8M12 16.8v.1", 18.0, 1.8, color)
}

/// The sensor button: an eye, struck through while text is hidden.
pub fn eye(color: Color, hidden: bool) -> El {
    let eye = "M2.5 12c2.2-4 5.5-6.2 9.5-6.2s7.3 2.2 9.5 6.2c-2.2 4-5.5 6.2-9.5 6.2s-7.3-2.2-9.5-6.2M12 9.2a2.8 2.8 0 1 1 0 5.6a2.8 2.8 0 1 1 0-5.6";
    let d = if hidden { format!("{eye}M4 20L20 4") } else { eye.to_owned() };
    icon(&d, 19.0, 1.8, color)
}

pub fn send(color: Color) -> El {
    canvas(Shape::new().view_box(24.0, 24.0).fill_svg("M3.4 20.4l17.45-7.48a1 1 0 0 0 0-1.84L3.4 3.6a.99.99 0 0 0-1.39.91L2 9.12c0 .5.37.93.87.99L17 12L2.87 13.88c-.5.07-.87.5-.87 1l.01 4.61c0 .71.73 1.2 1.39.91z", color))
        .size(20.0, 20.0)
}

/// The app's mark, as on its icon: a chat bubble holding a prompt and a cursor.
pub fn mark(accent: Color, ink: Color, size: f32) -> El {
    canvas(
        Shape::new()
            .view_box(1024.0, 1024.0)
            .fill_svg("M285 100h454a185 185 0 0 1 185 185v454a185 185 0 0 1-185 185H285a185 185 0 0 1-185-185V285a185 185 0 0 1 185-185z", accent)
            .fill_svg("M330 270h364a96 96 0 0 1 96 96v236a96 96 0 0 1-96 96H452l-118 92a14 14 0 0 1-22-13l12-79a96 96 0 0 1-90-96V366a96 96 0 0 1 96-96z", Color::WHITE)
            .stroke_svg("M386 410l92 74-92 74", 44.0 * size / 1024.0, LineCap::Round, ink) // stroke widths are in points
            .fill_svg("M542 530h124a22 22 0 0 1 0 44H542a22 22 0 0 1 0-44z", ink),
    )
    .size(size, size)
}

/// The delivery mark after an outgoing message: a clock, one tick, two ticks, or two blue ticks.
pub fn status(status: i8, p: &Pal, on_bubble: Color) -> El {
    let grey = on_bubble.alpha(0.55);
    let shape = Shape::new().view_box(18.0, 12.0);
    let shape = match status {
        STATUS_FAILED => return rune::text("!").font(crate::theme::ty::BADGE).color(p.danger),
        STATUS_PENDING => shape.stroke_svg("M9 2.2a3.8 3.8 0 1 1 0 7.6a3.8 3.8 0 1 1 0-7.6M9 4v2.2l1.4 1", 1.3, LineCap::Round, grey),
        s if s >= STATUS_DELIVERED => {
            let c = if s >= STATUS_READ { p.tick_read } else { grey };
            shape.stroke_svg("M1.5 6.5l3 3L11 3M7.5 9.5L14 3", 1.5, LineCap::Round, c)
        }
        _ => shape.stroke_svg("M4 6.5l3 3L13.5 3", 1.5, LineCap::Round, grey),
    };
    canvas(shape).size(18.0, 12.0)
}

pub fn camera(color: Color) -> El {
    icon("M4 8h3l1.5-2h7L17 8h3v11H4zM12 11a3 3 0 1 1 0 6a3 3 0 1 1 0-6", 15.0, 1.9, color)
}

/// The default avatar for someone known only by number.
pub fn person(color: Color, size: f32) -> El {
    canvas(Shape::new().view_box(24.0, 24.0).fill_svg("M12 3.5a4.5 4.5 0 1 1 0 9a4.5 4.5 0 1 1 0-9M3.5 21c.6-4.4 4.1-7 8.5-7s7.9 2.6 8.5 7z", color))
        .size(size, size)
}

pub fn pin(color: Color) -> El {
    icon("M15 4l5 5l-3 1l-3 3l-1 4l-6-6l4-1l3-3zM9 15l-5 5", 15.0, 1.8, color)
}

pub fn archive(color: Color) -> El {
    icon("M4 5h16v4H4zM5 9v10h14V9M10 13h4", 18.0, 1.8, color)
}

/// The default avatar for a group.
pub fn group(color: Color, size: f32) -> El {
    canvas(Shape::new().view_box(24.0, 24.0).fill_svg(
        "M9 4.5a3.5 3.5 0 1 1 0 7a3.5 3.5 0 1 1 0-7M2.5 19c.4-3.4 3.1-5.5 6.5-5.5s6.1 2.1 6.5 5.5zM16.5 6a3 3 0 1 1 0 6a3 3 0 1 1 0-6M16.4 13.6c2.8.1 4.8 2 5.1 5.4h-4.6c-.2-2-1-3.9-2.4-5.1c.6-.2 1.2-.3 1.9-.3z",
        color,
    ))
    .size(size, size)
}

pub fn clip(color: Color) -> El {
    icon("M20 11.5l-7.8 7.8a5 5 0 0 1-7.1-7.1l8.1-8.1a3.3 3.3 0 0 1 4.7 4.7l-8.1 8.1a1.7 1.7 0 0 1-2.4-2.4l7.4-7.4", 20.0, 1.8, color)
}

pub fn doc(color: Color) -> El {
    icon("M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9 13h6M9 17h6", 15.0, 1.8, color)
}

pub fn video(color: Color) -> El {
    icon("M3 7h12v10H3zM15 10.5l6-3.5v10l-6-3.5", 15.0, 1.8, color)
}

pub fn phone(color: Color) -> El {
    icon("M5 4h4l2 5l-2.5 1.5a11 11 0 0 0 5 5l1.5-2.5l5 2v4a2 2 0 0 1-2 2A16 16 0 0 1 3 6a2 2 0 0 1 2-2", 20.0, 1.8, color)
}

/// The video call button: larger than the `video` mark on media.
pub fn video_call(color: Color) -> El {
    icon("M3 7h12v10H3zM15 10.5l6-3.5v10l-6-3.5", 22.0, 1.8, color)
}

/// A message kept to come back to.
pub fn bookmark(color: Color) -> El {
    icon("M7 4h10v16l-5-4l-5 4z", 18.0, 1.8, color)
}

pub fn link(color: Color) -> El {
    icon("M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1", 18.0, 1.8, color)
}

/// A reminder.
pub fn bell(color: Color) -> El {
    icon("M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 1.5h-15zM10 20.5h4", 18.0, 1.8, color)
}

/// Quiet hours: a moon.
pub fn moon(color: Color) -> El {
    icon("M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z", 17.0, 1.8, color)
}

/// A muted chat: a bell struck through.
pub fn muted(color: Color) -> El {
    icon("M6 16.5V11a6 6 0 0 1 9.3-5M18 11v5.5l1.5 1.5H8M10 20.5h4M4 4l16 16", 14.0, 1.8, color)
}

/// A voice message.
pub fn mic(color: Color) -> El {
    icon("M12 3.5a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0v-5a3 3 0 0 1 3-3M6 11.5a6 6 0 0 0 12 0M12 17.5V21", 20.0, 1.8, color)
}

pub fn clock(color: Color) -> El {
    icon("M12 3a9 9 0 1 1 0 18a9 9 0 1 1 0-18M12 7.5V12l3 2", 18.0, 2.0, color)
}
