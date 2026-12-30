//! Every screen together: the program look all screens show unless they have their own, a preview look made
//! ready and taken live with a fade, the master level and blackout, and each screen's output fed at its rate.

use std::time::{Duration, Instant};

use super::comp::{Comp, Scene};
use super::jpeg::Encoder;
use super::screen::{Output, Screen};
use super::web::Server;
use super::{Feel, Frame, led};

/// What a show or the flow asks of the screens.
#[derive(Clone, Debug, PartialEq)]
pub enum Cue {
    Blackout(bool),
    /// The master level, 0 to 1.
    Master(f32),
    /// Puts this look in preview.
    Ready(Scene),
    /// Takes the preview live over this many beats (0 cuts).
    Take(f32),
}

/// A screen's output as it runs.
#[derive(Debug, Default)]
struct Feed {
    due: Option<Instant>,
    picture: Frame,
    warped: Frame,
    rgb: Vec<u8>,
    packets: Vec<Vec<u8>>,
    seq: u8,
    socket: Option<std::net::UdpSocket>,
    web: Option<Server>,
    jpeg: Option<Encoder>,
    /// What the output reached last: an error to show by the screen.
    pub note: String,
    /// A fresh picture for the stage to draw, cleared once drawn.
    pub fresh: bool,
}

/// The screens and what they show.
#[derive(Debug)]
pub struct Rig {
    pub screens: Vec<Screen>,
    pub program: Scene,
    pub preview: Scene,
    pub looks: Vec<Scene>,
    pub master: f32,
    pub blackout: bool,
    /// The take under way: from this beat (or second when stopped), over this many.
    take: Option<(Scene, f64, f32)>,
    feeds: Vec<Feed>,
    comp: Comp,
    second: Comp,
    /// The preview drawn small for the editor.
    pub preview_frame: Frame,
    /// Widest the pictures are drawn here; phones run hot with more.
    pub most: u32,
    /// Widest a display's picture is drawn, and the share of each screen's rate kept: both lower when hot.
    pub display_most: u32,
    pub slow: f32,
    /// The program written to a file while recording.
    pub recording: Option<super::record::Recorder>,
    pub follow: super::follow::Follow,
}

impl Default for Rig {
    fn default() -> Self {
        let mut looks = super::look::built_in();
        for kept in super::look::dir().map(|d| super::look::all_in(&d)).unwrap_or_default() {
            match looks.iter_mut().find(|l| l.name == kept.name) {
                Some(l) => *l = kept,
                None => looks.push(kept),
            }
        }
        Self {
            screens: Vec::new(),
            program: looks[0].clone(),
            preview: looks[1].clone(),
            looks,
            master: 1.0,
            blackout: false,
            take: None,
            feeds: Vec::new(),
            comp: Comp::default(),
            second: Comp::default(),
            preview_frame: Frame::default(),
            most: 640,
            display_most: 1024,
            slow: 1.0,
            recording: None,
            follow: super::follow::Follow::default(),
        }
    }
}

fn clock(f: &Feel) -> f64 {
    if f.music.playing { f.music.beat } else { f64::from(f.time) * 2.0 }
}

impl Rig {
    pub fn apply(&mut self, cue: Cue, f: &Feel) {
        match cue {
            Cue::Blackout(on) => self.blackout = on,
            Cue::Master(m) => self.master = m.clamp(0.0, 1.0),
            Cue::Ready(s) => self.preview = s,
            Cue::Take(beats) => self.take(beats, f),
        }
    }

    /// Takes the preview live over `beats`; the old program goes to preview, ready to come back.
    pub fn take(&mut self, beats: f32, f: &Feel) {
        if beats <= 0.0 {
            std::mem::swap(&mut self.program, &mut self.preview);
            self.take = None;
        } else {
            self.take = Some((self.preview.clone(), clock(f), beats));
        }
    }

    /// How far a take is through, when one runs.
    pub fn taking(&self, f: &Feel) -> Option<f32> {
        self.take.as_ref().map(|(_, from, beats)| ((clock(f) - from) as f32 / beats).clamp(0.0, 1.0))
    }

    pub fn add(&mut self, s: Screen) {
        self.screens.push(s);
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.screens.len() {
            self.screens.remove(i);
            if i < self.feeds.len() {
                self.feeds.remove(i);
            }
        }
    }

    /// The newest picture a screen was given, for the stage to show on its face.
    pub fn picture(&self, i: usize) -> Option<&Frame> {
        self.feeds.get(i).map(|f| &f.picture).filter(|p| p.w > 0)
    }

    /// Whether a screen's picture changed since this was last asked.
    pub fn take_fresh(&mut self, i: usize) -> bool {
        self.feeds.get_mut(i).is_some_and(|f| std::mem::take(&mut f.fresh))
    }

    pub fn note(&self, i: usize) -> &str {
        self.feeds.get(i).map_or("", |f| f.note.as_str())
    }

    /// The web page's address for a screen sent as one, for its QR code.
    pub fn web_address(&self, i: usize) -> Option<String> {
        self.feeds.get(i)?.web.as_ref().map(Server::address)
    }

    /// Draws each screen whose frame is due and sends it on; `inputs` are the outside pictures by layer of the
    /// program (the music video first). Returns how many screens were drawn.
    pub fn tick(&mut self, now: Instant, f: &Feel, inputs: &[Option<&Frame>]) -> usize {
        self.feeds.resize_with(self.screens.len(), Feed::default);
        for c in self.follow.step(f, &self.looks, &self.program.name) {
            self.apply(c, f);
        }
        let mix = self.taking(f);
        if mix.is_some_and(|m| m >= 1.0)
            && let Some((s, ..)) = self.take.take()
        {
            self.preview = std::mem::replace(&mut self.program, s);
        }
        let mut drawn = 0;
        for (i, s) in self.screens.iter().enumerate() {
            let feed = &mut self.feeds[i];
            if !s.on || feed.due.is_some_and(|d| now < d) {
                continue;
            }
            let every = s.every().div_f32(self.slow.clamp(0.1, 1.0));
            let next = feed.due.map_or(now, |d| d + every);
            feed.due = Some(if next <= now { now + every } else { next });
            let display = matches!(s.output, Output::Display(_));
            let (w, h) = s.draw_size(if display { self.display_most } else { self.most });
            let scene = s.own.as_ref().unwrap_or(&self.program);
            let shown = self.comp.draw(scene, (w, h), f, inputs);
            feed.picture.fit(w, h);
            feed.picture.px.copy_from_slice(&shown.px);
            if let (Some(m), None, Some((next, ..))) = (mix, &s.own, &self.take) {
                let other = self.second.draw(next, (w, h), f, inputs);
                for (a, b) in feed.picture.px.as_chunks_mut::<4>().0.iter_mut().zip(other.px.as_chunks::<4>().0.iter())
                {
                    for k in 0..3 {
                        a[k] = (f32::from(a[k]) * (1.0 - m) + f32::from(b[k]) * m) as u8;
                    }
                }
            }
            let level = if self.blackout { 0.0 } else { self.master };
            if level < 1.0 {
                for c in feed.picture.px.as_chunks_mut::<4>().0.iter_mut() {
                    for v in &mut c[..3] {
                        *v = (f32::from(*v) * level) as u8;
                    }
                }
            }
            feed.fresh = true;
            drawn += 1;
            let plain = s.own.as_ref().unwrap_or(&self.program).plain_music() && mix.is_none() && s.warp.is_plain();
            send(s, feed, (level, plain), self.slow);
        }
        if let Some(rec) = &mut self.recording {
            let program = self.feeds.iter().zip(&self.screens).filter(|(_, s)| s.on && s.own.is_none());
            if let Some((feed, _)) = program.max_by_key(|(f, _)| f.picture.w) {
                rec.add(&feed.picture, now);
            }
        }
        drawn
    }

    /// Starts writing the program to `file`, or stops and finishes the one being written.
    pub fn record(&mut self, file: Option<&std::path::Path>) -> std::io::Result<()> {
        if let Some(rec) = self.recording.take() {
            rec.finish()?;
        }
        if let Some(f) = file {
            self.recording = Some(super::record::Recorder::create(f, 30)?);
        }
        Ok(())
    }

    /// Draws the preview look small for the editor, at most `w` wide.
    pub fn draw_preview(&mut self, w: u32, f: &Feel, inputs: &[Option<&Frame>]) -> &Frame {
        let shown = self.second.draw(&self.preview, (w, (w * 9 / 16).max(1)), f, inputs);
        self.preview_frame.fit(shown.w, shown.h);
        self.preview_frame.px.copy_from_slice(&shown.px);
        &self.preview_frame
    }
}

/// Sends a screen's picture out its output; a failure is noted by the screen, never stops the rest.
fn send(s: &Screen, feed: &mut Feed, (level, plain): (f32, bool), slow: f32) {
    let pic = if s.warp.is_plain() {
        &feed.picture
    } else {
        feed.warped.fit(feed.picture.w, feed.picture.h);
        s.warp.draw(&feed.picture, &mut feed.warped);
        &feed.warped
    };
    feed.seq = feed.seq.wrapping_add(1);
    let result: std::io::Result<()> = match &s.output {
        Output::None => Ok(()),
        Output::Display(n) => {
            super::display::post(*n, pic, level, plain, (s.rate as f32 * slow) as u32);
            Ok(())
        }
        Output::Web(port) => {
            if feed.web.as_ref().is_none_or(|w| w.port != *port && *port != 0) {
                feed.web = Server::start(*port).ok();
            }
            match &feed.web {
                Some(w) if w.viewers() > 0 => {
                    let enc = feed.jpeg.get_or_insert_with(|| Encoder::new(80));
                    w.publish(enc.encode(&pic.px, pic.w, pic.h));
                    Ok(())
                }
                Some(_) => Ok(()),
                None => Err(std::io::Error::other(format!("port {port} is taken"))),
            }
        }
        Output::Ddp(host) => {
            led::wired(pic, s.wiring, s.brightness, &mut feed.rgb);
            led::ddp(&feed.rgb, feed.seq, &mut feed.packets);
            udp(&mut feed.socket, &feed.packets, (host.as_str(), led::DDP_PORT))
        }
        Output::ArtNet { host, universe } => {
            led::wired(pic, s.wiring, s.brightness, &mut feed.rgb);
            led::artnet(&feed.rgb, *universe, feed.seq, &mut feed.packets);
            udp(&mut feed.socket, &feed.packets, (host.as_str(), 6454))
        }
    };
    feed.note = result.err().map(|e| e.to_string()).unwrap_or_default();
}

fn udp(socket: &mut Option<std::net::UdpSocket>, packets: &[Vec<u8>], to: (&str, u16)) -> std::io::Result<()> {
    if socket.is_none() {
        let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
        s.set_broadcast(true)?;
        *socket = Some(s);
    }
    let Some(s) = socket else { return Ok(()) };
    for p in packets {
        s.send_to(p, to)?;
    }
    Ok(())
}

/// Frames a screen waits before the next at its rate, for the thread that ticks the rig.
pub fn next_due(rig: &Rig) -> Duration {
    let fastest = rig.screens.iter().filter(|s| s.on).map(|s| s.rate).max().unwrap_or(1);
    Duration::from_secs_f32(1.0 / fastest.clamp(1, 120) as f32)
}

#[cfg(test)]
mod tests {
    use super::super::comp::{Layer, Source};
    use super::super::screen::Kind;
    use super::*;

    fn colour(c: [u8; 3]) -> Scene {
        Scene { name: format!("{c:?}"), layers: vec![Layer::new(Source::Colour(c))], fx: vec![] }
    }

    fn rig_with(kind: Kind) -> Rig {
        let mut r = Rig { program: colour([200, 0, 0]), preview: colour([0, 0, 200]), ..Rig::default() };
        r.add(Screen::new(kind, "s"));
        r
    }

    fn playing(beat: f64) -> Feel {
        let mut f = Feel::default();
        f.music.playing = true;
        f.music.beat = beat;
        f
    }

    #[test]
    fn a_screen_shows_the_program_look() {
        let mut r = rig_with(Kind::Matrix);
        assert_eq!(r.tick(Instant::now(), &Feel::default(), &[]), 1);
        assert_eq!(r.picture(0).expect("drawn").get(0, 0)[..3], [200, 0, 0]);
    }

    #[test]
    fn blackout_darkens_every_screen_and_lifting_it_brings_them_back() {
        let mut r = rig_with(Kind::Matrix);
        r.apply(Cue::Blackout(true), &Feel::default());
        let t = Instant::now();
        r.tick(t, &Feel::default(), &[]);
        assert_eq!(r.picture(0).expect("drawn").get(0, 0)[0], 0);
        r.apply(Cue::Blackout(false), &Feel::default());
        r.tick(t + Duration::from_secs(1), &Feel::default(), &[]);
        assert_eq!(r.picture(0).expect("drawn").get(0, 0)[0], 200);
    }

    #[test]
    fn the_master_level_scales_the_picture() {
        let mut r = rig_with(Kind::Matrix);
        r.apply(Cue::Master(0.5), &Feel::default());
        r.tick(Instant::now(), &Feel::default(), &[]);
        assert_eq!(r.picture(0).expect("drawn").get(0, 0)[0], 100);
    }

    #[test]
    fn a_take_over_four_beats_is_halfway_after_two_and_done_after_four() {
        let mut r = rig_with(Kind::Matrix);
        let t = Instant::now();
        r.apply(Cue::Take(4.0), &playing(8.0));
        r.tick(t, &playing(10.0), &[]);
        let p = r.picture(0).expect("drawn").get(0, 0);
        assert!((90..=110).contains(&p[0]) && (90..=110).contains(&p[2]), "{p:?}");
        r.tick(t + Duration::from_secs(1), &playing(12.5), &[]);
        assert_eq!(r.program.name, colour([0, 0, 200]).name, "the preview is live");
        assert_eq!(r.preview.name, colour([200, 0, 0]).name, "the old look waits in preview");
    }

    #[test]
    fn a_cut_swaps_program_and_preview_at_once() {
        let mut r = rig_with(Kind::Matrix);
        r.apply(Cue::Take(0.0), &Feel::default());
        r.tick(Instant::now(), &Feel::default(), &[]);
        assert_eq!(r.picture(0).expect("drawn").get(0, 0)[..3], [0, 0, 200]);
    }

    #[test]
    fn a_screen_is_not_drawn_again_before_its_rate_allows() {
        let mut r = rig_with(Kind::Matrix);
        let t = Instant::now();
        assert_eq!(r.tick(t, &Feel::default(), &[]), 1);
        assert_eq!(r.tick(t + Duration::from_millis(5), &Feel::default(), &[]), 0, "40 a second is 25 ms apart");
        assert_eq!(r.tick(t + Duration::from_millis(30), &Feel::default(), &[]), 1);
    }

    #[test]
    fn a_screen_with_its_own_look_ignores_the_program() {
        let mut r = rig_with(Kind::Matrix);
        r.screens[0].own = Some(colour([0, 90, 0]));
        r.tick(Instant::now(), &Feel::default(), &[]);
        assert_eq!(r.picture(0).expect("drawn").get(0, 0)[..3], [0, 90, 0]);
    }

    #[test]
    fn a_kept_look_made_ready_and_cut_to_is_live() {
        let mut r = rig_with(Kind::Matrix);
        let look = r.looks.iter().find(|l| l.name == "Visuals only").cloned().expect("built in");
        r.apply(Cue::Ready(look), &Feel::default());
        r.apply(Cue::Take(0.0), &Feel::default());
        assert_eq!(r.program.name, "Visuals only");
    }

    #[test]
    fn a_wall_is_drawn_no_wider_than_the_rig_allows() {
        let mut r = rig_with(Kind::LedWall);
        r.most = 256;
        r.tick(Instant::now(), &Feel::default(), &[]);
        assert_eq!(r.picture(0).expect("drawn").w, 256);
    }

    #[test]
    fn a_matrix_sends_its_pixels_over_ddp() {
        let rx = std::net::UdpSocket::bind("127.0.0.1:0").expect("binds");
        rx.set_read_timeout(Some(Duration::from_secs(2))).expect("timeout");
        let port = rx.local_addr().expect("addr").port();
        let mut r = rig_with(Kind::Matrix);
        let mut s = Screen::new(Kind::Matrix, "m");
        (s.pixels, s.brightness, s.output) = ((4, 2), 1.0, Output::None);
        r.screens[0] = s;
        r.tick(Instant::now(), &Feel::default(), &[]);
        let feed = &mut r.feeds[0];
        led::wired(&feed.picture, Wiring::default(), 1.0, &mut feed.rgb);
        led::ddp(&feed.rgb, 1, &mut feed.packets);
        udp(&mut feed.socket, &feed.packets, ("127.0.0.1", port)).expect("sends");
        let mut buf = [0u8; 64];
        let n = rx.recv(&mut buf).expect("arrives");
        assert_eq!(n, 10 + 4 * 2 * 3);
        assert!(buf[10] > 100 && buf[11] == 0, "red through the LED gamma, no green");
    }

    use super::super::screen::Wiring;
}
