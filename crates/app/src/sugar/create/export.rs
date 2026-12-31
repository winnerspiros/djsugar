//! The export sheet: what is written, as how many files, in which formats and how loud, with how long and how large
//! it will be; then the bar while it is made, and what to do with the files.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use djsugar_engine::audio_out::AudioFormat as Format;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::{BODY, Cr, Create, SMALL, SUGAR, fade, kit, say};
use crate::create::export::{self, Job, Level, Options, Parts, RATES, REPEATS, Range, Tail};
use crate::state::{State, Target};
use crate::sugar::hit;

/// What a press on the export sheet touched, each choice by its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ex {
    Range(u8),
    Parts(u8),
    /// A format written or not, and its quality stepped to the next.
    Format(u8),
    Quality(u8),
    Rate(u8),
    Tail(u8),
    Repeats(u8),
    Level(u8),
    Mono,
    Master,
    Go,
    Stop,
    /// The file just made, on a deck.
    Deck,
    /// The files just made to another app on a phone, or their folder opened on a computer.
    Share,
}

#[derive(Debug, Default)]
pub struct Sheet {
    options: Option<Options>,
    job: Option<Arc<Job>>,
    /// The files made last.
    pub(super) made: Vec<PathBuf>,
}

impl Sheet {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

fn options_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-export.json"))
}

impl Create {
    /// What was picked the last time, or to begin with the format songs are saved in.
    pub(super) fn export_options(&mut self, s: &State) -> &mut Options {
        let picked = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat);
        self.out.options.get_or_insert_with(|| {
            let kept = options_file().filter(|_| !cfg!(test)).and_then(|f| std::fs::read(f).ok());
            kept.and_then(|b| serde_json::from_slice(&b).ok()).map(|v| Options::from_json(&v)).unwrap_or_else(|| {
                let mut o = Options::default();
                for f in &mut o.formats {
                    f.0 = f.1.kind() == picked.kind();
                    if f.0 {
                        f.1 = picked;
                    }
                }
                o
            })
        })
    }

    /// Starts writing the files as picked, unless some are being written.
    fn export_go(&mut self, s: &State) {
        if self.out.job.is_some() {
            return;
        }
        let o = self.export_options(s).clone();
        if let Some(f) = options_file().filter(|_| !cfg!(test)) {
            let _ = std::fs::write(f, o.to_json().to_string());
        }
        self.out.made.clear();
        let dir = crate::prepare::mix::export::default_dir();
        self.out.job = Some(export::start(self.whole(), o, self.pattern, dir));
    }

    pub(super) fn export_press(&mut self, s: &mut State, t: Ex) {
        let o = self.export_options(s);
        let at = usize::from;
        match t {
            Ex::Range(n) => o.range = Range::ALL[at(n)].0,
            Ex::Parts(n) => o.parts = Parts::ALL[at(n)].0,
            Ex::Format(n) => o.formats[at(n)].0 ^= true,
            Ex::Quality(n) => {
                let f = &mut o.formats[at(n)];
                let all = f.1.qualities();
                let next = all.iter().position(|q| *q == f.1.quality()).map_or(0, |i| (i + 1) % all.len());
                *f = (true, f.1.with_quality(all[next]));
            }
            Ex::Rate(n) => o.rate = RATES[at(n)],
            Ex::Tail(n) => o.tail = Tail::ALL[at(n)].0,
            Ex::Repeats(n) => o.repeats = REPEATS[at(n)],
            Ex::Level(n) => o.level = Level::ALL[at(n)].0,
            Ex::Mono => o.mono ^= true,
            Ex::Master => o.master ^= true,
            Ex::Go => self.export_go(s),
            Ex::Stop => {
                if let Some(j) = &self.out.job {
                    j.cancel.store(true, Ordering::Relaxed);
                }
            }
            Ex::Share => self.export_share(s),
            Ex::Deck => {
                if let Some(f) = self.out.made.first().cloned() {
                    let title = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    match s.play_file(&f, &title) {
                        Some(d) => say(s, format!("{title} plays on deck {}", d + 1)),
                        None => say(s, "Both decks are playing".into()),
                    }
                }
            }
        }
    }

    fn export_share(&self, s: &mut State) {
        let files = self.out.made.clone();
        #[cfg(target_os = "android")]
        {
            // Beside the screen: a long song may have to be copied first.
            let sent = std::thread::Builder::new().name("create-share".into()).spawn(move || {
                if !crate::open::send_sounds(&files) {
                    crate::log::note("Create could not share its export");
                }
            });
            if let Err(e) = sent {
                say(s, format!("It cannot be shared: {e}"));
            }
        }
        #[cfg(not(target_os = "android"))]
        if let Some(dir) = files.first().and_then(|f| f.parent())
            && !crate::open::open(&dir.to_string_lossy())
        {
            say(s, format!("The files are in {}", dir.display()));
        }
    }

    /// Takes a finished export: told of, and looked for by the library.
    pub(super) fn export_tick(&mut self, s: &mut State) {
        let Some(got) = self.out.job.as_ref().and_then(|j| j.take()) else { return };
        self.out.job = None;
        match got {
            Ok(files) => {
                let first = files.first().and_then(|f| f.file_name()).unwrap_or_default().to_string_lossy();
                say(
                    s,
                    match files.len() {
                        1 => format!("Saved {first} to the library"),
                        n => format!("Saved {n} files to the library"),
                    },
                );
                self.out.made = files;
                s.scan();
            }
            Err(e) => say(s, e),
        }
    }

    pub(super) fn export_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let o = self.export_options(s).clone();
        let t = |x: Ex| Target::Create(Cr::Out(x));
        let two = r.w >= 620.0;
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        // What to do with the files made stands over the button that makes them where the room is narrow.
        let foot = if two || self.out.made.is_empty() || self.out.job.is_some() { 68.0 } else { 68.0 + 52.0 };
        let body = Rect::new(r.x + kit::S3, r.y + kit::S2, r.w - 2.0 * kit::S3, r.h - foot - kit::S2);
        let w = if two { (body.w - kit::S5) / 2.0 } else { body.w };
        let scroll = self.sheet.scroll;
        self.sheet.ground(s, body);
        // Rows run on under the foot, which is drawn over them: half a row there says that there is more.
        let (from, view) = (s.hits.len(), body);
        let body = Rect { h: body.h + foot, ..body };
        let mut left = Rect::new(body.x, body.y - scroll, w, body.h);
        // The left side: what is written.
        let range = Range::ALL.iter().enumerate().map(|(i, x)| (x.1, x.0 == o.range, t(Ex::Range(i as u8))));
        left.y = kit::choices(p, s, (left, body), "What", h, range);
        let parts = Parts::ALL.iter().enumerate().map(|(i, x)| (x.1, x.0 == o.parts, t(Ex::Parts(i as u8))));
        left.y = kit::choices(p, s, (left, body), "As", h, parts);
        if kit::within(body, Rect::new(left.x, left.y, 1.0, kit::S4 + h)) {
            p.text(left.x, left.y + 11.0, kit::CAPTION, "Formats, all from one render");
        }
        // A card for each: its name writes it or not, its quality under it steps to the next.
        let gap = kit::S1 + 2.0;
        let fw = (w - (o.formats.len() - 1) as f32 * gap) / o.formats.len() as f32;
        for (i, (on, f)) in o.formats.iter().enumerate() {
            let card = Rect::new(left.x + i as f32 * (fw + gap), left.y + kit::S4, fw, 2.0 * h);
            if kit::within(body, Rect { h, ..card }) {
                format_card(p, s, card, (*on, *f), [t(Ex::Format(i as u8)), t(Ex::Quality(i as u8))]);
            }
        }
        left.y += kit::S4 + 2.0 * h + kit::S3;
        // The right side, or under it: how it sounds.
        let mut right = if two { Rect::new(body.x + w + kit::S5, body.y - scroll, w, body.h) } else { left };
        let tails = Tail::ALL.iter().enumerate().map(|(i, x)| (x.1, x.0 == o.tail, t(Ex::Tail(i as u8))));
        right.y = kit::choices(p, s, (right, body), "The end", h, tails);
        let times = ["Once", "2x", "4x", "8x"];
        let times = REPEATS.iter().enumerate().map(|(i, x)| (times[i], *x == o.repeats, t(Ex::Repeats(i as u8))));
        right.y = kit::choices(p, s, (right, body), "Played", h, times);
        let levels = Level::ALL.iter().enumerate().map(|(i, x)| (x.1, x.0 == o.level, t(Ex::Level(i as u8))));
        right.y = if matches!(o.parts, Parts::Channels | Parts::Strips) {
            let master = [("Master effects too", o.master, t(Ex::Master)), ("Mono", o.mono, t(Ex::Mono))];
            kit::choices(p, s, (right, body), "Stems keep their level, to add up to the mix", h, master)
        } else {
            kit::choices(p, s, (right, body), "How loud", h, levels.chain([("Mono", o.mono, t(Ex::Mono))]))
        };
        let rates = ["44.1 kHz", "48 kHz", "88.2 kHz", "96 kHz"];
        let rates = RATES.iter().enumerate().map(|(i, x)| (rates[i], *x == o.rate, t(Ex::Rate(i as u8))));
        right.y = kit::choices(p, s, (right, body), "Sample rate", h, rates);
        let low = left.y.max(right.y) + scroll;
        self.sheet.end(low - view.y, view.h);
        kit::cut_hits(s, from, view.y + view.h);
        p.layer();
        self.export_foot(p, s, Rect::new(r.x, r.y + r.h - foot, r.w, foot), &o);
    }

    /// How long and large it will be and the button that makes it; while it is made, how far it is.
    fn export_foot(&mut self, p: &mut Painter, s: &mut State, r: Rect, o: &Options) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::LINE);
        let bw = 128.0;
        let b = Rect::new(r.x + r.w - bw - kit::S3, r.y + r.h - 58.0, bw, kit::TOUCH);
        let x = r.x + kit::S3;
        let line_y = r.y + r.h - 68.0;
        if let Some(j) = &self.out.job {
            let k = j.progress().clamp(0.0, 1.0);
            let bar = Rect::new(x, line_y + 38.0, b.x - x - kit::S3, 8.0);
            p.text(x, line_y + 26.0, BODY, &format!("Making it: {:.0}%", k * 100.0));
            p.rect(bar.x, bar.y, bar.w, bar.h, 4.0, kit::INK0);
            p.rect(bar.x, bar.y, (bar.w * k).max(8.0), bar.h, 4.0, SUGAR);
            kit::button(p, s, b, "Stop", kit::Look::Plain, Target::Create(Cr::Out(Ex::Stop)));
            return;
        }
        let (secs, files, bytes) = o.size(&self.project, self.pattern);
        let whole = secs.round() as u64;
        let clock = if secs < 10.0 { format!("{secs:.1} s") } else { format!("{}:{:02}", whole / 60, whole % 60) };
        let size = match bytes as f64 / 1e6 {
            mb if mb < 1.0 => format!("{:.0} kB", mb * 1000.0),
            mb if mb < 1000.0 => format!("{mb:.0} MB"),
            mb => format!("{:.1} GB", mb / 1000.0),
        };
        let what = match files {
            0 => "Nothing plays there yet, or no format is picked".to_owned(),
            1 => format!("{clock} long, about {size}"),
            n => format!("{n} files, up to {clock} long, about {size}"),
        };
        // The files made last: beside the button, or over it.
        let mut end = b.x;
        if !self.out.made.is_empty() {
            let place = if cfg!(target_os = "android") {
                (kit::Icon::Link, "Share")
            } else {
                (kit::Icon::Files, "Open folder")
            };
            let deck = (kit::Icon::Play, "Play on a deck");
            let both = [(place, Ex::Share), (deck, Ex::Deck)];
            let over = r.h > 100.0;
            let w = if over { (r.w - 2.0 * kit::S3 - kit::S2) / 2.0 } else { 132.0 };
            let mut at = if over { Rect::new(x, r.y + kit::S2, w, kit::TOUCH) } else { Rect { w, ..b } };
            for ((mark, word), t) in both.into_iter().filter(|x| x.1 != Ex::Share || !cfg!(target_os = "ios")) {
                if !over {
                    end -= w + kit::S2;
                    at.x = end;
                }
                kit::tool(p, s, at, (Some(mark), word), kit::Look::Plain, Target::Create(Cr::Out(t)));
                at.x += w + kit::S2;
            }
        }
        let (line, room) = (Style { colour: kit::TEXT2, ..BODY }, end - x - kit::S3);
        p.text_in(x, line_y + 26.0, room, line, &what);
        let dir = crate::prepare::mix::export::default_dir();
        p.text_in(x, line_y + 46.0, room, SMALL, &format!("Into {}", dir.display()));
        let face = (Some(kit::Icon::Export), "Export");
        kit::tool(p, s, b, face, kit::Look::Main(SUGAR), Target::Create(Cr::Out(Ex::Go)));
    }
}

/// A format as one card, lit when it is written: its name on top, its quality below, each touched in its own half.
fn format_card(p: &mut Painter, s: &mut State, r: Rect, (on, f): (bool, Format), [name, quality]: [Target; 2]) {
    let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Plain };
    let (d, ink) = kit::face(p, s, r, look, name);
    let (top, low) = (Rect { h: d.h / 2.0, ..d }, Rect { y: d.y + d.h / 2.0, h: d.h / 2.0, ..d });
    let lit = kit::lift(s, quality);
    p.rect(low.x, low.y, low.w, low.h, kit::R2, fade(ink, (lit * 40.0) as u32));
    p.rect(low.x + kit::S2, low.y, low.w - kit::S4, 1.0, 0.0, fade(ink, 0x30));
    kit::centred(p, top, Style { colour: ink, ..BODY }, f.kind());
    let how = f.quality_name().replace(" kbit/s", "k").replace(" bit float", " float");
    kit::centred(p, low, Style { colour: ink, ..SMALL }, &how);
    let (top, low) = (Rect { h: r.h / 2.0, ..r }, Rect { y: r.y + r.h / 2.0, h: r.h / 2.0, ..r });
    hit(s, top, name);
    hit(s, low, quality);
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    #[test]
    fn the_sheet_picks_and_exports_and_plays_on_a_deck() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let tap = |s: &mut State, t: Cr| {
            paint_at(s, 915.0, 412.0);
            let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
            let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.create_press(t, at);
            s.create_release(t, at);
        };
        s.with_create(|c, s| c.press(s, Cr::Export));
        for t in [Ex::Range(2), Ex::Parts(1), Ex::Format(3), Ex::Quality(3), Ex::Tail(1), Ex::Repeats(1)] {
            paint_at(&mut s, 915.0, 412.0);
            if s.rect_of(Target::Create(Cr::Out(t))).is_none() {
                s.create.sheet.wheel(-1000.0);
            }
            tap(&mut s, Cr::Out(t));
            s.create.sheet.scroll = 0.0;
        }
        let o = s.create.out.options.clone().unwrap();
        assert_eq!((o.range, o.parts, o.tail, o.repeats), (Range::Pattern, Parts::Channels, Tail::Cut, 2));
        assert!(o.formats[3].0 && o.formats[3].1.quality() == 32, "the quality after 24 bit: {:?}", o.formats[3]);
        s.create.out.made = vec!["/Music/Beat.ogg".into()];
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (1920.0, 1080.0)] {
            paint_at(&mut s, w, h);
            assert!([Ex::Share, Ex::Deck].iter().all(|t| s.rect_of(Target::Create(Cr::Out(*t))).is_some()));
            let r = s.rect_of(Target::Create(Cr::Out(Ex::Go))).unwrap();
            assert!(r.x + r.w <= w && r.y + r.h <= h + 1.0, "{w}: {r:?}");
            for x in s.hits.iter().filter(|x| matches!(x.target, Target::Create(Cr::Out(_)))) {
                assert!(x.rect.x >= 0.0 && x.rect.x + x.rect.w <= w + 1.0, "{w}: {x:?}");
                let cut = x.rect.y + x.rect.h >= r.y - 60.0;
                assert!(x.rect.h >= if cut { 24.0 } else { 40.0 }, "{w}: {x:?}");
            }
        }
    }
}
