//! Small motions that say something is going on or just happened: a pulse while waiting, dots
//! while someone types, a flash on the message a key acted on, a bell that rings once.
//!
//! Each one runs only while its state lasts, and the waits stop moving after a while: frames are
//! asked for only then, so an idle or long-offline app draws nothing.

use std::time::{Duration, Instant};

use rune::{Color, El, Tx, el, row, text};

use crate::State;
use crate::theme::{Pal, ty};

/// How often a running motion draws.
const FRAME: Duration = Duration::from_millis(33);
/// How long a flash on a message lasts.
pub const FLASH_FOR: Duration = Duration::from_millis(900);
/// How long a wait keeps moving before it stays still: being offline for an hour mustn't cost
/// an hour of frames.
const WAIT_MOVES: Duration = Duration::from_secs(20);
/// How long a reminder's bell rings once it's due.
const RING_FOR: i64 = 2;
/// How long a message the user sent may wait before its clock stops pulsing.
const PENDING_PULSES: i64 = 20;

/// Where a repeating motion of `period` is at `t`, from 0 to 1.
pub fn phase(t: Duration, period: f32) -> f32 {
    (t.as_secs_f32() / period).fract()
}

/// A soft pulse between `low` and 1 at phase `x`.
pub fn pulse(x: f32, low: f32) -> f32 {
    let wave = 0.5 - 0.5 * (x * std::f32::consts::TAU).cos();
    low + (1.0 - low) * wave
}

/// How strong a flash that started `since` ago still is, from 1 down to 0.
pub fn flash_level(since: Duration) -> f32 {
    let x = since.as_secs_f32() / FLASH_FOR.as_secs_f32();
    if x >= 1.0 { 0.0 } else { (1.0 - x).powi(2) }
}

/// The angle of a bell that started ringing `since` seconds ago: a few swings that die down.
pub fn ring_angle(since: f32) -> f32 {
    if !(0.0..RING_FOR as f32).contains(&since) {
        return 0.0;
    }
    let damp = 1.0 - since / RING_FOR as f32;
    0.35 * damp * (since * 18.0).sin()
}

/// What's going on that moves. The view reads each part; `any` says whether frames are needed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moving {
    pub downloading: bool,
    pub searching: bool,
    pub connecting: bool,
    pub typing: bool,
    pub pending: bool,
    pub flash: bool,
    pub ringing: bool,
}

impl Moving {
    pub fn any(&self) -> bool {
        self.downloading || self.searching || self.connecting || self.typing || self.pending || self.flash || self.ringing
    }
}

impl State {
    /// Time since the app started, the clock every motion reads.
    pub fn motion_t(&self) -> Duration {
        self.epoch.elapsed()
    }

    /// What moves now.
    pub fn moving(&self) -> Moving {
        let now = Instant::now();
        let secs = crate::organize::now();
        // A download that failed says nothing, so its pulse stops after a while like any wait.
        let open_downloads = self.download_since.is_some_and(|at| now - at < WAIT_MOVES) && self.messages.iter().rev().take(200).any(|m| self.downloading.contains(&m.id));
        let q = self.search.text.trim();
        Moving {
            downloading: open_downloads,
            searching: q.chars().count() >= 2 && self.hits_for != q && self.search_since.is_some_and(|at| now - at < WAIT_MOVES),
            connecting: matches!(self.conn, crate::Conn::Connecting | crate::Conn::Offline) && now - self.conn_since < WAIT_MOVES,
            typing: !self.typing.is_empty(),
            pending: self.messages.iter().rev().take(20).any(|m| self.pends(m, secs)),
            flash: self.flash.as_ref().is_some_and(|(_, at)| now - *at < FLASH_FOR),
            ringing: self.local.snoozed.values().any(|at| (0..RING_FOR).contains(&(secs - at))),
        }
    }

    /// A message of the user's that went out a moment ago and still waits for the server.
    pub fn pends(&self, m: &crate::bridge::Msg, now: i64) -> bool {
        m.from_me && m.status == crate::bridge::STATUS_PENDING && now - m.ts < PENDING_PULSES
    }

    /// Runs each frame: asks for the next one while something moves. Whether the view changed.
    pub fn tick_motion(&mut self, tx: &mut Tx) -> bool {
        let moving = self.moving();
        if moving.any() {
            self.was_moving = true;
            tx.wake_after(FRAME);
            return true;
        }
        // The last frame of a motion draws it at rest.
        std::mem::replace(&mut self.was_moving, false)
    }

    /// Flashes message `id` of the open chat: the one a key jumped to or copied.
    pub fn flash(&mut self, id: &str, tx: &mut Tx) {
        self.flash = Some((id.to_owned(), Instant::now()));
        self.was_moving = true;
        tx.wake_after(FRAME);
    }

    /// How strong message `id`'s flash is, from 0 to 1.
    pub fn flash_of(&self, id: &str) -> f32 {
        self.flash.as_ref().filter(|(f, _)| f == id).map_or(0.0, |(_, at)| flash_level(at.elapsed()))
    }

    /// The pulse every wait shares, from `low` to 1.
    pub fn wait_pulse(&self, low: f32) -> f32 {
        pulse(phase(self.motion_t(), 1.2), low)
    }
}

/// "typing" and three dots that rise one after another.
pub fn typing(label: String, t: Duration, color: Color, font: rune::tok::TextStyle) -> El {
    let mut r = row().gap(2.0).center_y().child(text(label).font(font).color(color).truncate().shrink());
    for i in 0..3 {
        let a = pulse((phase(t, 1.1) - i as f32 * 0.18).rem_euclid(1.0), 0.25);
        r = r.child(el().size(4.0, 4.0).radius(2.0).fill(color.alpha(a)));
    }
    r.pl(1.0)
}

/// A thin bar with a segment running across it, for a wait of unknown length.
pub fn running_bar(key: &str, t: Duration, p: &Pal) -> El {
    let x = phase(t, 1.1);
    // The segment grows in, runs, and leaves: before it, itself and after it share the width.
    let start = (x * 1.3 - 0.3).clamp(0.0, 1.0);
    let end = (x * 1.3).clamp(0.0, 1.0);
    row().key(key.to_owned()).w_full().h(2.0).radius(1.0).clip_rounded(1.0)
        .child(el().grow(start).h_full())
        .child(el().grow(end - start).h_full().fill(p.accent))
        .child(el().grow(1.0 - end).h_full())
}

/// A badge that breathes while what it marks downloads.
pub fn fetching(label: &str, t: Duration, fg: Color, fill: Color) -> El {
    let a = pulse(phase(t, 1.2), 0.45);
    text(label.to_owned()).font(ty::NAME).color(fg.alpha(a)).px(14.0).py(8.0).radius(18.0).fill(fill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motions_start_and_end_where_they_should() {
        assert_eq!(pulse(0.0, 0.3), 0.3);
        assert!((pulse(0.5, 0.3) - 1.0).abs() < 1e-5);
        assert_eq!(flash_level(Duration::ZERO), 1.0);
        assert_eq!(flash_level(FLASH_FOR), 0.0);
        assert_eq!(ring_angle(-0.1), 0.0);
        assert_eq!(ring_angle(RING_FOR as f32), 0.0);
        assert!(ring_angle(0.08).abs() > 0.1, "it swings at first");
        assert!((phase(Duration::from_millis(1650), 1.1) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_long_wait_stops_moving() {
        let mut s = State { conn: crate::Conn::Connecting, ..State::default() };
        s.conn_since = Instant::now();
        assert!(s.moving().connecting);
        s.conn_since = Instant::now() - WAIT_MOVES;
        assert!(!s.moving().any(), "offline for long draws nothing");
        let now = crate::organize::now();
        s.messages = vec![crate::bridge::Msg { from_me: true, status: 0, ts: now - 2, ..Default::default() }];
        assert!(s.moving().pending);
        s.messages[0].ts = now - PENDING_PULSES - 1;
        assert!(!s.moving().pending, "a message stuck offline stops pulsing");
        // A download that failed never lands: its pulse stops too.
        s.messages[0].id = "d".into();
        s.downloading.insert("d".into());
        s.download_since = Some(Instant::now());
        assert!(s.moving().downloading);
        s.download_since = Some(Instant::now() - WAIT_MOVES);
        assert!(!s.moving().any(), "a failed download keeps the app awake");
    }
}
