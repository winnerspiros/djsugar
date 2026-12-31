//! The project sheet's page for sound cards: where Create and the decks are heard, what is recorded from, the driver,
//! the buffer and the rate, how far behind the sound comes, and a tone to hear that all of it works.

use std::sync::{Arc, Mutex};

use djsugar_studio::Sample;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit;
use super::record::Rc;
use super::{BODY, Cr, Create, SMALL, SUGAR, hit, say};
use crate::settings::{BUFFERS, Kind, Opt, RATES, spec};
use crate::state::{State, Target};

/// What a press on the page touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Au {
    /// A device to play from, 0 the system's own; and the pair of its channels.
    Out(u8),
    Pair(u16),
    /// An input to record from, as the recorder lists them.
    In(u16),
    Driver(u8),
    Buffer(u8),
    Rate(u8),
    /// Looks for devices again.
    Again,
    /// A short tone out of the device picked.
    Tone,
    /// Listens for how late the input comes.
    Measure,
}

/// A device by name, with how many channels it has.
type Card = (String, u16);
type Found = Arc<Mutex<Option<Vec<Card>>>>;

/// The devices found last, and the look for them under way.
#[derive(Debug, Default)]
pub struct Panel {
    pub(super) outs: Vec<Card>,
    looking: Option<Found>,
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.looking.is_some()
    }
}

const LINE: f32 = 52.0;

/// How long `frames` last, for reading.
fn millis(frames: u32, rate: u32) -> String {
    format!("{frames} - {:.1} ms", f64::from(frames) * 1000.0 / f64::from(rate.max(1)))
}

/// Two notes a fifth apart, up and down gently, on the left and then the right, so the sides are told apart too.
fn tone(rate: f32) -> Sample {
    let n = (rate * 0.4) as usize;
    let side = |hz: f32, first: bool| -> Vec<f32> {
        let half = (0..n).map(|i| {
            let t = i as f32 / n as f32;
            (i as f32 * hz * std::f32::consts::TAU / rate).sin() * 0.25 * (t * std::f32::consts::PI).sin()
        });
        let quiet = std::iter::repeat_n(0.0, n);
        if first { half.chain(quiet).collect() } else { quiet.chain(half).collect() }
    };
    Sample::stereo(rate, side(440.0, true), side(660.0, false))
}

impl Create {
    /// Looks for what sound cards there are, off this thread: a driver can take its time to answer.
    pub(super) fn find_cards(&mut self) {
        if cfg!(test) {
            return;
        }
        // Asked again while still looking, as when the driver changes, the last answer is the one waited for.
        self.rec.look();
        let found: Found = Arc::default();
        let to = found.clone();
        let made = std::thread::Builder::new().name("create-cards".into()).spawn(move || {
            let all = djsugar_engine::output_devices().into_iter().map(|d| (d.name, d.channels)).collect();
            if let Ok(mut f) = to.lock() {
                *f = Some(all);
            }
        });
        self.cards.looking = made.is_ok().then_some(found);
    }

    pub(super) fn cards_tick(&mut self) {
        let Some(got) = self.cards.looking.as_ref().and_then(|f| f.lock().ok()?.take()) else { return };
        (self.cards.outs, self.cards.looking) = (got, None);
    }

    pub(super) fn audio_press(&mut self, s: &mut State, t: Au) {
        // The device is opened anew by most of these, and the tone plays over what a take goes by: it would have a hole.
        let breaks = matches!(t, Au::Out(_) | Au::Pair(_) | Au::Driver(_) | Au::Buffer(_) | Au::In(_) | Au::Tone);
        if self.rec.recording() && breaks {
            return say(s, "End the take first".into());
        }
        match t {
            Au::Out(n) => {
                let device = usize::from(n).checked_sub(1).and_then(|i| self.cards.outs.get(i)).map(|c| c.0.clone());
                s.play_from(device.unwrap_or_default(), 0);
            }
            Au::Pair(pair) => {
                let device = s.outs.first().map(|o| o.device.clone()).unwrap_or_default();
                s.play_from(device, pair);
            }
            Au::In(i) => self.rec_press(s, Rc::Input(i)),
            Au::Driver(n) => {
                s.set_pref(Opt::Driver, n);
                self.find_cards();
            }
            Au::Buffer(n) => s.set_pref(Opt::Buffer, n),
            Au::Rate(n) => s.set_pref(Opt::SampleRate, n),
            Au::Again => {
                self.find_cards();
                say(s, "Looking for sound cards again".into());
            }
            Au::Tone => {
                if self.start(s)
                    && let Some(desk) = &mut self.booth
                {
                    let x = tone(desk.rate);
                    let n = x.len();
                    desk.play(&super::edit::doc::whole(x), desk.rate, 0..n, false);
                }
            }
            Au::Measure => self.rec_press(s, Rc::Measure),
        }
    }

    pub(super) fn audio_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = |x: Au| Target::Create(Cr::Audio(x));
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let two = r.w >= 620.0;
        let w = if two { (r.w - 3.0 * kit::S3) / 2.0 } else { r.w - 2.0 * kit::S3 };
        self.sheet.ground(s, r);
        let top = r.y + kit::S2 - self.sheet.scroll;
        let mut left = Rect::new(r.x + kit::S3, top, w, r.h);
        let caption = |p: &mut Painter, at: &mut Rect, text: &str| {
            if kit::within(r, Rect::new(at.x, at.y, 1.0, 14.0)) {
                p.text(at.x, at.y + 11.0, kit::CAPTION, text);
            }
            at.y += kit::S4;
        };
        // A device's row: its name, a line about it, lit when it is the one in use.
        let row = |p: &mut Painter, s: &mut State, at: &mut Rect, (name, about): (&str, &str), on: bool, go: Au| {
            let b = Rect::new(at.x, at.y, at.w, LINE - kit::S1);
            at.y += LINE;
            if !kit::within(r, b) {
                return;
            }
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, if on { SUGAR } else { kit::LINE_SOFT });
            p.text_in(b.x + kit::S3, b.y + 20.0, b.w - 2.0 * kit::S3, BODY, name);
            p.text_in(b.x + kit::S3, b.y + 37.0, b.w - 2.0 * kit::S3, Style { colour: kit::TEXT2, ..SMALL }, about);
            hit(s, b, t(go));
        };

        caption(p, &mut left, "Sound comes out of");
        let (device, pair) = s.outs.first().map_or((String::new(), 0), |o| (o.device.clone(), o.pair));
        row(p, s, &mut left, ("The system's own", "Follows what the system is set to"), device.is_empty(), Au::Out(0));
        for (i, (name, channels)) in self.cards.outs.iter().enumerate().take(200) {
            let about = format!("{channels} channels");
            row(p, s, &mut left, (name, &about), device == *name, Au::Out(i as u8 + 1));
        }
        let gone = !device.is_empty() && !self.cards.busy() && self.cards.outs.iter().all(|c| c.0 != device);
        if gone && kit::within(r, Rect::new(left.x, left.y, 1.0, 24.0)) {
            p.text_in(left.x, left.y + 14.0, w, SMALL, &format!("{device} is not plugged in"));
        }
        left.y += if gone { 24.0 } else { 0.0 };
        let channels = self.cards.outs.iter().find(|c| c.0 == device).map_or(2, |c| c.1);
        if channels > 3 {
            let names: Vec<String> = (0..channels / 2).map(|k| format!("{} + {}", 2 * k + 1, 2 * k + 2)).collect();
            let pairs = names.iter().zip(0u16..).map(|(n, k)| (n.as_str(), k == pair, t(Au::Pair(k))));
            left.y = kit::choices(p, s, (left, r), "On its channels", h, pairs);
        }
        let find = if self.cards.busy() { "Looking..." } else { "Look again" };
        let tries = [("Play a tone", false, t(Au::Tone)), (find, self.cards.busy(), t(Au::Again))];
        left.y = kit::choices(p, s, (left, r), "", h, tries);

        let mut right = if two { Rect::new(left.x + w + kit::S3, top, w, r.h) } else { left };
        caption(p, &mut right, "Recordings come from");
        let (inputs, now) = self.rec.inputs();
        for (i, name) in inputs.iter().enumerate() {
            let late = self.rec.late_of(name);
            let about = match late {
                _ if i + 1 == inputs.len() => "The decks and Create, as they are heard".to_owned(),
                Some(ms) => format!("Measured {ms:.0} ms late: takes are moved to match"),
                None => "Not measured: takes are moved by a guess".to_owned(),
            };
            row(p, s, &mut right, (name, &about), i == now, Au::In(i as u16));
        }
        right.y = kit::choices(p, s, (right, r), "", h, [("Measure how late it is", false, t(Au::Measure))]);

        let names = |o: Opt| if let Kind::Menu(n) = spec(o).kind { n } else { &[][..] };
        let at = |o: Opt, s: &State| usize::from(s.settings.get(o));
        let driver = at(Opt::Driver, s);
        // Only what runs here is offered, and the one picked, to be seen.
        let drivers = names(Opt::Driver).iter().enumerate();
        let drivers = drivers.filter(|(i, _)| *i == driver || djsugar_engine::driver_present(*i));
        let drivers: Vec<_> = drivers.map(|(i, n)| (*n, i == driver, t(Au::Driver(i as u8)))).collect();
        if drivers.len() > 1 {
            right.y = kit::choices(p, s, (right, r), "Driver", h, drivers);
        }
        let buffer = at(Opt::Buffer, s);
        let sizes: Vec<String> =
            BUFFERS.iter().map(|b| b.map_or("The device's own".into(), |n| millis(n, s.out_rate))).collect();
        let sizes = sizes.iter().enumerate().map(|(i, n)| (n.as_str(), i == buffer, t(Au::Buffer(i as u8))));
        right.y = kit::choices(p, s, (right, r), "Buffer: smaller answers sooner, larger is safer", h, sizes);
        let rate = at(Opt::SampleRate, s);
        let rates = names(Opt::SampleRate).iter().enumerate().take(RATES.len());
        let rates: Vec<_> = rates.map(|(i, n)| (*n, i == rate, t(Au::Rate(i as u8)))).collect();
        right.y = kit::choices(p, s, (right, r), "Sample rate, from the next start", h, rates);
        let held = s.control.as_deref().map_or(0.0, |c| c.value("[App]", "output_latency_ms"));
        let mut now = format!("Now {:.1} kHz", f64::from(s.out_rate) / 1000.0);
        if held > 0.0 {
            now += &format!(", {held:.1} ms a buffer");
        }
        let missed = s.control.as_deref().map_or(0.0, |c| c.value("[App]", "audio_latency_overload_count"));
        if missed > 0.0 {
            now += &format!(", {missed:.0} dropouts so far");
        }
        let told = [now].into_iter().chain(s.control.as_deref().and_then(|c| c.route_status().into_iter().next()));
        for line in told.filter(|l| !l.is_empty()) {
            if kit::within(r, Rect::new(right.x, right.y, 1.0, 16.0)) {
                p.text_in(right.x, right.y + 12.0, w, SMALL, &line);
            }
            right.y += 18.0;
        }
        self.sheet.end(left.y.max(right.y) - top, r.h - kit::S2);
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_files::AUDIO;
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    #[test]
    fn a_buffer_is_told_in_time_and_the_tone_is_left_then_right() {
        assert_eq!(millis(256, 48_000), "256 - 5.3 ms");
        let x = tone(8_000.0);
        let loud = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let half = x.len() / 2;
        assert!(loud(&x.left[..half]) > 0.2 && loud(&x.left[half..]) == 0.0);
        assert!(loud(&x.right[half..]) > 0.2 && loud(&x.right[..half]) == 0.0);
    }

    #[test]
    fn the_audio_page_picks_devices_channels_and_the_buffer_and_fits_every_screen() {
        let dir = std::env::temp_dir().join(format!("create-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s.create.files, s.create.sheet.tab) = (true, AUDIO);
        s.create.cards.outs = vec![("Speakers".into(), 2), ("Interface".into(), 8)];
        s.create.rec.offer(&["Mic", "Interface in"]);
        let tap = |s: &mut State, a: Au| {
            paint_at(s, 1920.0, 1600.0);
            let r = s.rect_of(Target::Create(Cr::Audio(a))).unwrap_or_else(|| panic!("{a:?} is on the screen"));
            let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.create_press(Cr::Audio(a), at);
            s.create_release(Cr::Audio(a), at);
        };
        tap(&mut s, Au::Out(2));
        tap(&mut s, Au::Pair(2));
        assert_eq!((s.outs[0].device.as_str(), s.outs[0].pair), ("Interface", 2));
        assert_eq!(crate::settings::outputs()[0].device, "Interface", "kept for the next start");
        tap(&mut s, Au::Out(1));
        assert_eq!((s.outs[0].device.as_str(), s.outs[0].pair), ("Speakers", 0));
        tap(&mut s, Au::Out(0));
        assert_eq!(s.outs[0].device, "");
        tap(&mut s, Au::Buffer(3));
        tap(&mut s, Au::Rate(2));
        assert_eq!((s.settings.get(Opt::Buffer), s.settings.get(Opt::SampleRate)), (3, 2));
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (800.0, 360.0), (1366.0, 768.0)] {
            s.create.sheet.scroll = 0.0;
            paint_at(&mut s, w, h);
            let mut seen = 0;
            for x in s.hits.iter().filter(|x| matches!(x.target, Target::Create(Cr::Audio(_)))) {
                let r = x.rect;
                seen += 1;
                assert!(r.x >= 0.0 && r.x + r.w <= w + 1.0 && r.y + r.h <= h + 1.0 && r.h >= 40.0, "{w}: {x:?}");
            }
            assert!(seen >= 3, "{w}x{h}: {seen}");
        }
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
