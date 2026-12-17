//! Voice messages, played in their bubble.

use std::time::Duration;

use rune::{AudioClip, AudioClipPlayer, El, Tx, col, el, row, text};

use crate::bridge::{Command, Msg};
use crate::theme::{Pal, ty};
use crate::{State, icons};

/// The voice message playing or paused, by message id.
pub struct Voice {
    pub id: String,
    player: AudioClipPlayer,
}

/// How far a voice message has played, for its bubble.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Progress {
    pub playing: bool,
    /// Played so far, in thousandths of its length.
    pub permille: u32,
    pub secs: u32,
    pub total: u32,
}

/// "1:05" for a length in seconds.
pub fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// What a voice message's bubble says under its bar: where it is while playing, else how long it
/// runs (`length`, as the bridge gives it) or how large it is.
pub fn label(progress: Option<Progress>, length: &str, size: u64) -> String {
    match progress {
        Some(p) => format!("{} / {}", clock(p.secs), clock(p.total)),
        None if !length.is_empty() => length.to_owned(),
        None => crate::ui::size_label(size),
    }
}

impl Voice {
    fn progress(&self) -> Progress {
        let (at, all) = (self.player.frame_position(), self.player.total_frames().max(1));
        let rate = u64::from(self.player.sample_rate().max(1));
        Progress { playing: self.player.is_playing(), permille: (at * 1000 / all).min(1000) as u32, secs: (at / rate) as u32, total: (all / rate) as u32 }
    }

    fn ended(&self) -> bool {
        !self.player.is_playing() && self.player.frame_position() >= self.player.total_frames()
    }
}

impl State {
    /// Where message `id` is in its playback, if it's the one loaded.
    pub fn voice_progress(&self, id: &str) -> Option<Progress> {
        self.voice.as_ref().filter(|v| v.id == id).map(Voice::progress)
    }

    /// Plays voice message `idx`, or pauses it while it plays. One not downloaded yet is fetched
    /// first and plays once it lands.
    pub fn play_voice(&mut self, idx: usize, tx: &mut Tx) {
        let (Some(open), Some(m)) = (&self.open, self.messages.get(idx)) else { return };
        if m.file.is_empty() {
            let (jid, id) = (open.jid.clone(), m.id.clone());
            if self.downloading.insert(id.clone()) {
                self.download_since = Some(std::time::Instant::now());
                self.send(Command::Download { jid, id });
            }
            return;
        }
        if let Some(v) = self.voice.as_ref().filter(|v| v.id == m.id && !v.ended()) {
            if v.player.is_playing() { v.player.pause() } else { v.player.play() }
            tx.wake_after(Duration::from_millis(50));
            return;
        }
        // Dropping the last one stops it.
        self.voice = None;
        let player = AudioClip::from_file(&m.file).ok().and_then(|clip| AudioClipPlayer::open(clip).ok());
        let Some(player) = player else {
            self.notify("Can't play this voice message", tx);
            return;
        };
        if let Some(w) = &self.waker {
            player.set_waker(w.clone());
        }
        player.play();
        self.voice = Some(Voice { id: m.id.clone(), player });
        tx.wake_after(Duration::from_millis(50));
    }

    /// Runs each frame: keeps the bar moving while a voice message plays, and lets go of one
    /// that ended. Whether the view changed.
    pub fn tick_voice(&mut self, tx: &mut Tx) -> bool {
        let Some(v) = &self.voice else { return false };
        let _ = v.player.take_events();
        if v.ended() {
            self.voice = None;
            return true;
        }
        if v.player.is_playing() {
            tx.wake_after(Duration::from_millis(100));
            return true;
        }
        false
    }
}

/// A voice message in its bubble: a play button, a bar that fills as it plays, and its length.
pub fn card(m: &Msg, idx: usize, progress: Option<Progress>, fetching: bool, p: &Pal) -> El {
    let ink = p.bubble_text;
    let playing = progress.is_some_and(|g| g.playing);
    let mark = if m.file.is_empty() { if fetching { "…" } else { "↓" } } else if playing { "❚❚" } else { "▶" };
    let button = el().key(format!("voice/{}", m.id)).role("button").label(if playing { "Pause" } else { "Play voice message" })
        .size(38.0, 38.0).radius(19.0).center().fill(ink.alpha(0.12)).hover_fill(ink.alpha(0.2)).cursor(rune::Cursor::Pointer)
        .child(text(mark).font(ty::NAME).color(ink))
        .on_press(move |s: &mut State, tx: &mut Tx| s.play_voice(idx, tx));
    let done = progress.map_or(0.0, |g| g.permille as f32 / 1000.0);
    let bar = row().w(190.0).h(4.0).radius(2.0).fill(ink.alpha(0.18)).clip_rounded(2.0)
        .child(el().w(190.0 * done).h(4.0).fill(p.tick_read));
    row().min_w(250.0).px(8.0).py(8.0).gap(10.0).center_y()
        .child(button)
        .child(col().gap(7.0)
            .child(bar)
            .child(row().gap(6.0).center_y()
                .child(icons::mic(ink.alpha(0.55)).size(13.0, 13.0))
                .child(text(label(progress, &m.caption, m.size)).font(ty::META).color(ink.alpha(0.6)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_where_it_is_or_how_long_it_runs() {
        let playing = Progress { playing: true, permille: 500, secs: 21, total: 65 };
        assert_eq!(label(Some(playing), "1:05", 9000), "0:21 / 1:05");
        assert_eq!(label(None, "1:05", 9000), "1:05");
        assert_eq!(label(None, "", 9000), "9 KB", "older messages kept no length");
        assert_eq!(clock(125), "2:05");
    }
}
