//! The preview player, `[PreviewDeck1]`: listens to a track in the headphones without loading it on a deck. It plays into the cue (headphone) mix
//! only, so the audience never hears it. Controls: `play`, `playposition` (0 to 1; set it to seek), `duration`, `track_loaded` and `volume`. The
//! audio arrives over a wait-free queue, and audio it is done with goes back over another to be freed off the audio thread, as deck tracks do.

use std::sync::Arc;

use djsugar_control::{Behavior, ControlHandle, ControlRegistry};

use crate::controls::Edge;
use crate::track::Audio;

pub const PREVIEW_GROUP: &str = "[PreviewDeck1]";
/// Beat jumps the player has buttons for; it has no beat grid, so a beat is
/// taken as half a second (120 BPM).
const JUMPS: [f64; 2] = [1.0, 4.0];
const BEAT_SECONDS: f64 = 0.5;
/// How many times its own speed a held fwd or back scans through the track.
const SEARCH_SPEED: f64 = 3.0;

/// The other side of the player's queues, for [`crate::AudioEngine::preview`].
pub(crate) struct PreviewInput {
    audio: rtrb::Producer<(Option<Arc<Audio>>, bool)>,
    done: rtrb::Consumer<Arc<Audio>>,
}

impl PreviewInput {
    /// Puts `audio` in the player at its start, playing if `play`, or
    /// empties it. Frees audio the player has finished with.
    pub(crate) fn send(&mut self, audio: Option<Arc<Audio>>, play: bool) {
        while self.done.pop().is_ok() {}
        let _ = self.audio.push((audio, play));
    }
}

pub(crate) struct Preview {
    audio: Option<Arc<Audio>>,
    /// Play position in source frames.
    pos: f64,
    /// Source frames per output frame.
    step: f64,
    rate: f64,
    play: ControlHandle,
    play_indicator: ControlHandle,
    /// fwd and back: held, they scan through the track at three times its speed, playing or not, as a deck's do.
    search: [ControlHandle; 2],
    /// Speed added by a held fwd or back, read once per buffer.
    seek: f64,
    position: ControlHandle,
    duration: ControlHandle,
    loaded: ControlHandle,
    volume: ControlHandle,
    stop: ControlHandle,
    pregain: ControlHandle,
    eject: (ControlHandle, Edge),
    /// `beatjump_N_forward` and `_backward` for each of [`JUMPS`].
    jumps: [[(ControlHandle, Edge); 2]; 2],
    /// The position this player last published, so a different one is a seek.
    written: f64,
    gain: f32,
    incoming: rtrb::Consumer<(Option<Arc<Audio>>, bool)>,
    done: rtrb::Producer<Arc<Audio>>,
}

impl Preview {
    pub(crate) fn new(reg: &ControlRegistry, sample_rate: f64) -> (Self, PreviewInput) {
        let g = PREVIEW_GROUP;
        let (audio_tx, incoming) = rtrb::RingBuffer::new(8);
        let (done, done_rx) = rtrb::RingBuffer::new(16);
        // Stored only: with no beat grid there is nothing to snap to.
        reg.toggle(g, "quantize");
        (
            Preview {
                audio: None,
                pos: 0.0,
                step: 1.0,
                rate: sample_rate,
                play: reg.toggle(g, "play"),
                play_indicator: reg.indicator(g, "play_indicator", 1.0),
                search: [reg.push(g, "fwd"), reg.push(g, "back")],
                seek: 0.0,
                position: reg.create(g, "playposition", 0.0, 0.0, 1.0, Behavior::Linear),
                duration: reg.indicator(g, "duration", 86_400.0),
                loaded: reg.indicator(g, "track_loaded", 1.0),
                volume: reg.create(g, "volume", 1.0, 0.0, 1.0, Behavior::Linear),
                stop: reg.push(g, "stop"),
                pregain: reg.create(g, "pregain", 1.0, 0.0, 4.0, Behavior::CenteredOnDefault),
                eject: (reg.push(g, "eject"), Edge::default()),
                jumps: JUMPS.map(|n| {
                    ["forward", "backward"].map(|d| (reg.push(g, &format!("beatjump_{n}_{d}")), Edge::default()))
                }),
                written: 0.0,
                gain: 0.0,
                incoming,
                done,
            },
            PreviewInput { audio: audio_tx, done: done_rx },
        )
    }

    fn len(&self) -> f64 {
        self.audio.as_ref().map_or(0.0, |a| a.len() as f64)
    }

    /// Takes new audio and seeks; once per buffer, before [`Preview::next`].
    pub(crate) fn update(&mut self) {
        while let Ok((audio, play)) = self.incoming.pop() {
            if let Some(old) = std::mem::replace(&mut self.audio, audio) {
                // If the queue is full it is freed here; rare and harmless.
                let _ = self.done.push(old);
            }
            self.pos = 0.0;
            self.written = 0.0;
            self.position.set(0.0);
            self.play.set_bool(play && self.audio.is_some());
            self.step = self.audio.as_ref().map_or(1.0, |a| a.sample_rate as f64 / self.rate);
        }
        if self.eject.1.pressed(&self.eject.0) {
            if let Some(old) = self.audio.take() {
                let _ = self.done.push(old);
            }
            self.pos = 0.0;
        }
        let rate = self.audio.as_ref().map_or(1.0, |a| a.sample_rate as f64);
        let len = self.len();
        for (n, pair) in JUMPS.iter().zip(self.jumps.iter_mut()) {
            for (dir, (c, edge)) in [1.0, -1.0].iter().zip(pair.iter_mut()) {
                if edge.pressed(c) {
                    self.pos = (self.pos + dir * n * BEAT_SECONDS * rate).clamp(0.0, len);
                    self.written = self.pos / len.max(1.0);
                    self.position.set(self.written);
                }
            }
        }
        self.loaded.set_bool(self.audio.is_some());
        self.duration.set(self.audio.as_ref().map_or(0.0, |a| a.duration()));
        let wanted = self.position.get();
        if (wanted - self.written).abs() > 1e-9 {
            self.pos = wanted.clamp(0.0, 1.0) * self.len();
            self.written = wanted;
        }
        if self.audio.is_none() || self.stop.get_bool() {
            self.play.set_bool(false);
        }
        self.seek = SEARCH_SPEED * (self.search[0].get_bool() as i8 - self.search[1].get_bool() as i8) as f64;
        self.play_indicator.set_bool(self.play.get_bool());
    }

    /// The next frame of the preview, for the cue mix.
    #[inline]
    pub(crate) fn next(&mut self) -> [f32; 2] {
        let playing = self.play.get_bool();
        let moving = playing || self.seek != 0.0;
        // A short ramp, so starting and stopping don't click.
        let target = if moving { (self.volume.get() * self.pregain.get()) as f32 } else { 0.0 };
        self.gain += (target - self.gain) * 0.002;
        let Some(audio) = &self.audio else {
            return [0.0; 2];
        };
        if self.gain < 1e-4 && !moving {
            return [0.0; 2];
        }
        let i = self.pos as usize;
        let t = (self.pos - i as f64) as f32;
        let (a, b) = (audio.frame(i), audio.frame(i + 1));
        self.pos = (self.pos + self.step * (f64::from(u8::from(playing)) + self.seek)).max(0.0);
        let g = self.gain;
        [(a[0] + (b[0] - a[0]) * t) * g, (a[1] + (b[1] - a[1]) * t) * g]
    }

    /// Publishes where it is, and stops at the end; once per buffer.
    pub(crate) fn publish(&mut self) {
        let len = self.len();
        if len <= 0.0 {
            return;
        }
        if self.pos >= len {
            self.pos = 0.0;
            self.play.set_bool(false);
            self.play_indicator.set_bool(false);
        }
        self.written = self.pos / len;
        self.position.set(self.written);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_from_where_it_is_set_and_stops_at_the_end() {
        let reg = ControlRegistry::new();
        let (mut p, mut input) = Preview::new(&reg, 100.0);
        let frames: Vec<[f32; 2]> = (0..100).map(|i| [i as f32 / 100.0; 2]).collect();
        input.send(Some(Arc::new(Audio::from_frames(100, frames))), false);
        p.update();
        assert!(reg.get(PREVIEW_GROUP, "track_loaded").unwrap().get_bool());
        assert_eq!(reg.get(PREVIEW_GROUP, "duration").unwrap().get(), 1.0);
        // Stopped, it is silent.
        assert_eq!(p.next(), [0.0; 2]);

        reg.get(PREVIEW_GROUP, "playposition").unwrap().set(0.5);
        reg.get(PREVIEW_GROUP, "play").unwrap().set(1.0);
        p.update();
        let mut last = [0.0; 2];
        for _ in 0..40 {
            last = p.next();
        }
        p.publish();
        assert!(last[0] > 0.0);
        let at = reg.get(PREVIEW_GROUP, "playposition").unwrap().get();
        assert!((at - 0.9).abs() < 1e-6, "{at}");

        for _ in 0..20 {
            p.next();
        }
        p.publish();
        assert!(!reg.get(PREVIEW_GROUP, "play").unwrap().get_bool());

        input.send(None, true);
        p.update();
        assert!(!reg.get(PREVIEW_GROUP, "track_loaded").unwrap().get_bool());
    }

    #[test]
    fn beat_jumps_move_by_half_a_second_a_beat_and_eject_empties_it() {
        let reg = ControlRegistry::new();
        let (mut p, mut input) = Preview::new(&reg, 100.0);
        input.send(Some(Arc::new(Audio::from_frames(100, vec![[0.5; 2]; 1000]))), false);
        p.update();
        let c = |k: &str| reg.get(PREVIEW_GROUP, k).unwrap();
        let press = |k: &str| {
            c(k).set_bool(true);
            c(k).set_bool(false);
        };
        press("beatjump_4_forward");
        p.update();
        assert!((c("playposition").get() - 0.2).abs() < 1e-9);
        press("beatjump_1_backward");
        p.update();
        assert!((c("playposition").get() - 0.15).abs() < 1e-9);
        assert!(reg.get(PREVIEW_GROUP, "quantize").is_some());
        press("eject");
        p.update();
        assert!(!c("track_loaded").get_bool());
    }

    #[test]
    fn fwd_and_back_scan_three_times_as_fast_and_the_indicator_follows_play() {
        let reg = ControlRegistry::new();
        let (mut p, mut input) = Preview::new(&reg, 100.0);
        input.send(Some(Arc::new(Audio::from_frames(100, vec![[0.5; 2]; 1000]))), false);
        p.update();
        let c = |k: &str| reg.get(PREVIEW_GROUP, k).unwrap();
        // Stopped, fwd held still moves it, three frames a frame.
        c("fwd").set_bool(true);
        p.update();
        for _ in 0..10 {
            p.next();
        }
        p.publish();
        assert!((c("playposition").get() - 0.03).abs() < 1e-9);
        c("fwd").set_bool(false);
        // Playing with back held goes back twice as fast as it plays.
        c("play").set_bool(true);
        c("back").set_bool(true);
        p.update();
        assert!(c("play_indicator").get_bool());
        for _ in 0..10 {
            p.next();
        }
        p.publish();
        assert!((c("playposition").get() - 0.01).abs() < 1e-9);
        c("back").set_bool(false);
        c("play").set_bool(false);
        p.update();
        assert!(!c("play_indicator").get_bool());
    }
}
