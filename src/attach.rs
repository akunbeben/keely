//! Files waiting above the composer. Each shows a picture of itself, and a press previews the
//! file before it is sent.

use std::path::{Path, PathBuf};

use rune::{Color, El, Image, ImageCache, SurfaceFit, Tx, col, el, row, text};

use crate::theme::{Pal, ty};
use crate::ui::{peek, size_label};
use crate::{State, icons};

const TILE: f32 = 72.0;
/// Longest side of a thumbnail in points: enough for a wide or tall picture to fill its tile.
const THUMB: f32 = 160.0;

/// How a file goes out, by its name. The bridge decides the same way in `sendFileAs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Photo,
    Video,
    Document,
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn kind(path: &Path) -> Kind {
    match extension(path).as_str() {
        "jpg" | "jpeg" | "png" => Kind::Photo,
        "mp4" | "mov" | "3gp" => Kind::Video,
        _ => Kind::Document,
    }
}

/// Whether Rune decodes this file itself. Quick Look draws the others, on macOS.
fn decodes(path: &Path) -> bool {
    matches!(extension(path).as_str(), "jpg" | "jpeg" | "png" | "webp")
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The picture of an attached file.
pub enum Thumb {
    /// Quick Look is drawing it.
    #[cfg(target_os = "macos")]
    Drawing(std::sync::mpsc::Receiver<Vec<u8>>),
    Image(Image),
    /// The file has no picture; its icon stands in.
    Missing,
}

impl Thumb {
    fn start(path: &Path, cache: &ImageCache, waker: &rune::Waker) -> Self {
        if decodes(path) {
            return Self::Image(cache.file_scaled(path, THUMB, 2.0));
        }
        #[cfg(target_os = "macos")]
        return Self::Drawing(crate::preview::thumbnail(path, (THUMB * 2.0) as u32, waker.clone()));
        #[cfg(not(target_os = "macos"))]
        {
            let _ = waker;
            Self::Missing
        }
    }

    /// Takes the picture Quick Look drew, once it has.
    fn advance(&mut self, cache: &ImageCache) {
        #[cfg(target_os = "macos")]
        if let Self::Drawing(drawn) = self {
            use std::sync::mpsc::TryRecvError;
            match drawn.try_recv() {
                Ok(png) => *self = Self::Image(cache.load(png)),
                Err(TryRecvError::Disconnected) => *self = Self::Missing,
                Err(TryRecvError::Empty) => {}
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = cache;
    }

    pub fn image(&self) -> Option<&Image> {
        match self {
            Self::Image(img) if img.is_ready() => Some(img),
            _ => None,
        }
    }
}

impl State {
    /// Loads the pictures of the files in the composer and drops those of files that left it.
    pub fn sync_thumbs(&mut self) {
        let (Some(cache), Some(waker)) = (&self.cache, &self.waker) else { return };
        self.thumbs.retain(|path, _| self.attachments.contains(path));
        for path in &self.attachments {
            self.thumbs.entry(path.clone()).or_insert_with(|| Thumb::start(path, cache, waker)).advance(cache);
        }
    }

    /// Previews a file before it is sent.
    fn preview_attachment(&mut self, path: &Path, tx: &mut Tx) {
        self.show_file(&path.to_string_lossy(), &file_name(path), tx);
    }
}

/// The files waiting to be sent, each removable.
pub fn tray(s: &State, p: &Pal) -> El {
    if s.attachments.is_empty() {
        return el();
    }
    let files = s.attachments.iter().enumerate().map(|(i, path)| tile(s, i, path, p));
    el().key("attachments").w_full().pt(10.0).fill(p.header).child(
        row().key("attachments-scroll").w_full().scroll_x().scroll_x_wheel(true).scroll_edge_fade(16.0)
            .child(row().px(16.0).gap(8.0).children(files.collect::<Vec<_>>())),
    )
}

/// A photo or video as a square picture. Any other file adds its name and size.
fn tile(s: &State, i: usize, path: &PathBuf, p: &Pal) -> El {
    let kind = kind(path);
    let name = file_name(path);
    let key = format!("att/{i}");
    let side = if kind == Kind::Document { 52.0 } else { TILE };
    let mut pic = el().size(side, side).radius(8.0).clip_rounded(8.0).center();
    let image = s.thumbs.get(path).and_then(Thumb::image);
    pic = match image {
        Some(img) => {
            let pic = pic.pixels_fit(img.pixels(), SurfaceFit::Fill);
            if s.revealed(&key) { pic } else { pic.blur(7.0) }
        }
        None => pic.fill(p.hover).child(match kind {
            Kind::Photo => icons::camera(p.muted),
            Kind::Video => icons::video(p.muted),
            Kind::Document => icons::doc(p.muted),
        }.size(24.0, 24.0)),
    };
    let mut tile = row().key(key.clone()).role("button").label(format!("Preview {name}")).h(TILE)
        .radius(8.0).fill(p.field).center_y().cursor(rune::Cursor::Pointer)
        .child(pic);
    tile = match kind {
        Kind::Video if image.is_some() => tile.help(name).child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(
                el().size(28.0, 28.0).radius(14.0).center().fill(Color::srgba(0x00000099)).child(text("▶").font(ty::SMALL).color(Color::WHITE)),
            ),
        ),
        Kind::Photo | Kind::Video => tile.help(name),
        Kind::Document => {
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            tile.pl(10.0).pr(34.0).gap(10.0).child(
                col().max_w(170.0).gap(2.0)
                    .child(text(name).font(ty::SMALL).color(p.text).truncate_middle())
                    .child(text(size_label(size)).font(ty::META).color(p.faint)),
            )
        }
    };
    let file = path.clone();
    tile.on_press(move |s: &mut State, tx: &mut Tx| s.preview_attachment(&file, tx))
        .on_hover_change(move |s: &mut State, on, _: &mut Tx| peek(s, &key, on))
        .child(
            el().key(format!("att-x/{i}")).role("button").label("Remove attachment").pin(None, Some(4.0), Some(4.0), None)
                .size(22.0, 22.0).radius(11.0).center().fill(Color::srgba(0x00000099)).hover_fill(Color::srgba(0x000000cc))
                .child(text("✕").font(ty::SMALL).color(Color::WHITE))
                .on_press(move |s: &mut State| {
                    if i < s.attachments.len() {
                        s.attachments.remove(i);
                    }
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_whatsapp_shows_as_media_is_media() {
        assert_eq!(kind(Path::new("/a/IMG.JPG")), Kind::Photo);
        assert_eq!(kind(Path::new("/a/clip.mov")), Kind::Video);
        // Sent as documents, though both have a picture.
        assert_eq!(kind(Path::new("/a/photo.heic")), Kind::Document);
        assert_eq!(kind(Path::new("/a/pic.webp")), Kind::Document);
        assert_eq!(kind(Path::new("/etc/hosts")), Kind::Document);
    }
}
