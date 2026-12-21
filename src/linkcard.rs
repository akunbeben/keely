//! The preview of a link typed in the composer, above it. The bridge fetches it; the message
//! carries it when it has loaded by the time of sending. One that fails can be loaded again.

use std::time::{Duration, Instant};

use rune::{El, Image, SurfaceFit, Tx, col, el, row, text};

use crate::State;
use crate::bridge::Command;
use crate::format;
use crate::theme::{Pal, ty};

/// How long the draft keeps still before its link is fetched, so typing one fetches once.
const SETTLE: Duration = Duration::from_millis(600);

pub struct LinkCard {
    /// The link as typed.
    pub link: String,
    pub stage: Stage,
    img: Option<Image>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Fetched once the draft keeps still until then.
    Settling(Instant),
    Loading,
    Ready { title: String, description: String },
    Failed,
}

/// The first link in a draft that reads as a whole web address.
pub fn first_link(draft: &str) -> Option<String> {
    format::links(draft).into_iter().find(|l| {
        let rest = l.split_once("://").map_or(l.as_str(), |(_, r)| r);
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        host.rsplit_once('.').is_some_and(|(name, tld)| !name.is_empty() && tld.chars().count() >= 2)
    })
}

/// The site a link is on, for the card's last line.
pub fn host(link: &str) -> &str {
    let rest = link.split_once("://").map_or(link, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// What the card does next.
#[derive(Debug, PartialEq)]
pub enum Step {
    Keep,
    Hide,
    /// A new link: show it, and fetch it once the draft settles.
    Show(String),
    Wait(Duration),
    Load,
}

/// The card's next step, from the card shown, the link the draft wants previewed and the time.
pub fn step(card: Option<(&str, &Stage)>, want: Option<&str>, now: Instant) -> Step {
    match (card, want) {
        (None, None) => Step::Keep,
        (Some(_), None) => Step::Hide,
        (Some((link, stage)), Some(w)) if link == w => match stage {
            Stage::Settling(at) if now < *at => Step::Wait(*at - now),
            Stage::Settling(_) => Step::Load,
            _ => Step::Keep,
        },
        (_, Some(w)) => Step::Show(w.to_owned()),
    }
}

/// The link a draft wants previewed, and the closed one still kept closed. A closed preview
/// stays closed while the draft's first link is that one.
pub fn wanted(first: Option<String>, closed: Option<String>) -> (Option<String>, Option<String>) {
    match closed {
        Some(c) if first.as_ref() == Some(&c) => (None, Some(c)),
        _ => (first, None),
    }
}

impl State {
    /// Runs each frame: follows the draft's link and fetches its preview once it settles.
    pub fn tick_link(&mut self, tx: &mut Tx) -> bool {
        // A caption, an edit, a forward or a scheduled message goes without a preview.
        let plain = self.open.is_some() && self.editing.is_none() && self.forward.is_none() && self.attachments.is_empty() && !self.scheduling;
        let first = if plain { first_link(&self.draft.text) } else { None };
        let (want, closed) = wanted(first, self.link_off.take());
        self.link_off = closed;
        let now = Instant::now();
        match step(self.link.as_ref().map(|c| (c.link.as_str(), &c.stage)), want.as_deref(), now) {
            Step::Keep => false,
            Step::Wait(d) => {
                tx.wake_after(d);
                false
            }
            Step::Hide => {
                self.link = None;
                true
            }
            Step::Show(link) => {
                self.link = Some(LinkCard { link, stage: Stage::Settling(now + SETTLE), img: None });
                tx.wake_after(SETTLE);
                true
            }
            Step::Load => {
                self.load_link();
                true
            }
        }
    }

    fn load_link(&mut self) {
        let Some(c) = &mut self.link else { return };
        c.stage = Stage::Loading;
        let link = c.link.clone();
        self.send(Command::LinkPreview { link });
    }

    /// The bridge's answer for `link`.
    pub fn link_loaded(&mut self, link: &str, title: String, description: String, image: &str, failed: bool) {
        let Some(c) = self.link.as_mut().filter(|c| c.link == link) else { return };
        c.stage = if failed { Stage::Failed } else { Stage::Ready { title, description } };
        c.img = match &self.cache {
            Some(cache) if !image.is_empty() => Some(cache.file_scaled(image, 64.0, 2.0)),
            _ => None,
        };
    }

    pub fn retry_link(&mut self) {
        if self.link.as_ref().is_some_and(|c| c.stage == Stage::Failed) {
            self.load_link();
        }
    }

    pub fn close_link(&mut self) {
        if let Some(c) = self.link.take() {
            self.link_off = Some(c.link);
        }
    }

    /// The link whose preview a message of `text` sends with it: loaded, and still in the text.
    pub fn link_to_send(&self, text: &str) -> String {
        match &self.link {
            Some(c) if matches!(c.stage, Stage::Ready { .. }) && text.contains(&c.link) => c.link.clone(),
            _ => String::new(),
        }
    }

    /// The preview's picture, once decoded.
    pub fn link_img_ready(&self) -> bool {
        self.link.as_ref().and_then(|c| c.img.as_ref()).is_some_and(Image::is_ready)
    }
}

/// The card above the composer: picture, title, description and site, or how loading went.
pub fn card(s: &State, p: &Pal) -> El {
    let Some(c) = &s.link else { return el() };
    let blur = |t: El| if s.sensor { t.blur(5.0) } else { t };
    let (title, description) = match &c.stage {
        Stage::Ready { title, description } => (text(title.clone()).font(ty::NAME).color(p.text), description.clone()),
        Stage::Failed => (text("Preview didn't load").font(ty::NAME).color(p.muted), String::new()),
        _ => (text("Loading preview").font(ty::NAME).color(p.faint), String::new()),
    };
    let mut lines = col().grow(1.0).shrink().px(10.0).py(8.0).gap(2.0).child(blur(title.truncate()));
    if !description.is_empty() {
        lines = lines.child(blur(text(description).font(ty::PREVIEW).color(p.muted).truncate()));
    }
    lines = lines.child(text(host(&c.link).to_owned()).font(ty::META).color(p.faint).truncate());
    let mut card = row().grow(1.0).shrink().radius(8.0).fill(p.field).clip_rounded(8.0).center_y();
    if let Some(img) = c.img.as_ref().filter(|i| i.is_ready()) {
        card = card.child(blur(el().size(64.0, 64.0).pixels_fit(img.pixels(), SurfaceFit::Fill)));
    }
    let mut bar = row().key("link-card").w_full().px(16.0).pt(10.0).gap(10.0).center_y().fill(p.header).child(card.child(lines));
    if c.stage == Stage::Failed {
        bar = bar.child(
            row().key("link-retry").role("button").label("Retry").h(30.0).px(12.0).radius(15.0).center_y()
                .fill(p.text.alpha(0.1)).hover_fill(p.text.alpha(0.16))
                .child(text("Retry").font(ty::SMALL).color(p.text).nowrap())
                .on_press(|s: &mut State| s.retry_link()),
        );
    }
    bar.child(
        row().key("link-close").role("button").label("Remove preview").h(30.0).px(8.0).radius(15.0).center_y().hover_fill(p.hover)
            .child(text("✕").font(ty::NAME).color(p.muted))
            .on_press(|s: &mut State| s.close_link()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_previews_its_first_whole_link() {
        assert_eq!(first_link("cek https://a.id/x, www.b.id").as_deref(), Some("https://a.id/x"));
        assert_eq!(first_link("still typing https://goo").as_deref(), None);
        assert_eq!(first_link("https://goo then www.b.co").as_deref(), Some("www.b.co"));
        assert_eq!(first_link("no link here"), None);
        assert_eq!(host("https://www.a.id/p?q"), "a.id");
        assert_eq!(host("www.b.id"), "b.id");
    }

    #[test]
    fn a_link_settles_then_loads_once() {
        let t = Instant::now();
        let settling = Stage::Settling(t + SETTLE);
        assert_eq!(step(None, Some("a.id"), t), Step::Show("a.id".into()));
        assert_eq!(step(Some(("a.id", &settling)), Some("a.id"), t), Step::Wait(SETTLE));
        assert_eq!(step(Some(("a.id", &settling)), Some("a.id"), t + SETTLE), Step::Load);
        assert_eq!(step(Some(("a.id", &Stage::Loading)), Some("a.id"), t), Step::Keep);
        assert_eq!(step(Some(("a.id", &Stage::Failed)), Some("a.id"), t), Step::Keep);
        // Typing on changes the link: it settles anew.
        assert_eq!(step(Some(("a.id", &Stage::Loading)), Some("a.id/x"), t), Step::Show("a.id/x".into()));
        assert_eq!(step(Some(("a.id", &Stage::Loading)), None, t), Step::Hide);
        assert_eq!(step(None, None, t), Step::Keep);
    }

    #[test]
    fn a_closed_preview_stays_closed_while_its_link_stays() {
        let a = || Some("a.id".to_owned());
        assert_eq!(wanted(a(), a()), (None, a()));
        assert_eq!(wanted(Some("b.id".into()), a()), (Some("b.id".into()), None));
        assert_eq!(wanted(None, a()), (None, None));
        assert_eq!(wanted(a(), None), (a(), None));
    }
}
