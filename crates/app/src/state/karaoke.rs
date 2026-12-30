//! Karaoke's taps and its turn each frame: the queue, the song put on a deck with its voice taken out, the
//! melody worked out from the vocal stem, each singer's voice tracked and scored, and the takes saved.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;

use djsugar_engine::karaoke::fx::Monitor;
use djsugar_engine::karaoke::lan;
use djsugar_engine::karaoke::melody::{self, Kind, Line, Note};
use djsugar_engine::karaoke::pitch::Live;
use djsugar_engine::karaoke::score::{Level, Scorer};
use djsugar_engine::karaoke::voice::{self, Voice};
use sugar_engine::Command;

use super::{Job, Shelf, Source, State, entry_key};
use crate::games::karaoke::ear::{self, Ear, Heard, Knobs};
use crate::games::karaoke::{
    COLOURS, COUNT, Input, Karaoke, Lead, Part, Score, Sing, Slider, Song, TEMPO_STEP, TEMPO_STEPS, Tap, Turn,
};
use crate::games::{self, karaoke};

/// The deck karaoke sings on, and the vocal stem's place among the stems.
const DECK: usize = 0;
const VOCAL: usize = 3;
/// Seconds the voice may take to come out before the singers are asked what to do.
const STEMS_WAIT: f64 = 60.0;
/// Seconds the words may take to be timed once the voice is out.
const WORDS_WAIT: f64 = 20.0;
/// A first line later than `INTRO` seconds is begun `LEAD_IN` seconds before.
const INTRO: f64 = 12.0;
const LEAD_IN: f64 = 4.0;
/// The shortest beat a count in takes a number on; a quicker tempo counts every other beat.
const SLOWEST_COUNT: f64 = 0.6;
/// Ticks the deck may stand still before the song is taken as over.
const STILL: u32 = 90;

impl State {
    pub(crate) fn games_tap(&mut self, t: games::Tap) {
        match t {
            games::Tap::Open(n) => {
                self.games.open = Some(n);
                let k = &mut self.games.karaoke;
                if !k.kept_read {
                    k.kept_read = true;
                    kept::read(k);
                }
                if k.singers.is_empty() {
                    let name = k.next_name();
                    k.seat(name, Input::Mic(String::new()));
                }
                // Listing the inputs asks the system about each device: slow on phones, so off the screen's thread.
                if k.listing.is_none() {
                    let (tx, rx) = channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(voice::microphones());
                    });
                    k.listing = Some(rx);
                }
                if !k.files_scanned && k.scan.is_none() {
                    let (tx, rx) = channel();
                    let roots = crate::library::roots();
                    std::thread::spawn(move || {
                        let _ = tx.send(karaoke::scan(&roots));
                    });
                    k.scan = Some(rx);
                }
            }
            games::Tap::Back => self.games.open = None,
            games::Tap::Karaoke(t) => self.karaoke_tap(t),
        }
    }

    fn karaoke_tap(&mut self, t: Tap) {
        let k = &mut self.games.karaoke;
        k.note = None;
        match t {
            Tap::AddSinger => {
                let name = k.next_name();
                k.seat(name, Input::Mic(String::new()));
            }
            Tap::Rename(i) => {
                let Some(g) = k.singers.get(usize::from(i)) else { return };
                self.name_buf = g.name.clone();
                self.caret = crate::edit::Caret { anchor: 0, at: self.name_buf.len() };
                self.naming = Some(Shelf::Tracks);
                self.naming_singer = Some(usize::from(i));
            }
            Tap::Input(i) => {
                let all = k.inputs();
                let Some(g) = k.singers.get_mut(usize::from(i)) else { return };
                let at = all.iter().position(|x| *x == g.input).map_or(0, |n| (n + 1) % all.len());
                g.input = all[at].clone();
            }
            Tap::RemoveSinger(i) => {
                let i = usize::from(i);
                if i < k.singers.len() {
                    k.singers.remove(i);
                    for turn in &mut k.queue {
                        turn.singers.retain(|&s| s != i);
                        turn.singers.iter_mut().filter(|s| **s > i).for_each(|s| *s -= 1);
                    }
                }
            }
            Tap::Level(n) => k.level = Level::ALL[usize::from(n).min(2)],
            Tap::Key(by) | Tap::SetKey(by) => {
                let base = if matches!(t, Tap::Key(_)) { k.key } else { 0 };
                k.key = (base + by).clamp(-12, 12);
                self.karaoke_apply();
            }
            Tap::SetTempo(by) => {
                k.tempo = by.clamp(-TEMPO_STEPS, TEMPO_STEPS);
                self.karaoke_apply();
            }
            Tap::SetDelay(n) => k.delay = (f64::from(n) * 0.02).clamp(0.0, 0.8),
            Tap::Delay(by) => k.delay = (k.delay + f64::from(by) * 0.01).clamp(0.0, 0.8),
            Tap::Rec => k.no_takes = !k.no_takes,
            Tap::Party(open) => {
                k.page = if open { karaoke::Page::Party } else { karaoke::Page::Home };
                k.scroll = Default::default();
            }
            Tap::Pane(n) => k.pane = karaoke::Pane::ALL[usize::from(n).min(3)],
            Tap::Panel => k.panel = !k.panel,
            Tap::Mixer => {
                let was = std::mem::replace(&mut k.pane, karaoke::Pane::Mix);
                k.panel = was != karaoke::Pane::Mix || !k.panel;
            }
            // Before the count ends the song stays where the count put it.
            Tap::Restart => {
                let Some(g) = k.sing.as_mut().filter(|g| g.started) else { return };
                for part in &mut g.parts {
                    let lines = part.scorer.lines().to_vec();
                    let (key, tuning) = (part.scorer.key, part.scorer.tuning);
                    part.scorer = Scorer::new(lines, part.scorer.level);
                    (part.scorer.key, part.scorer.tuning) = (key, tuning);
                    part.trail.clear();
                    (part.streak, part.rated) = (0, None);
                }
                let d = g.deck;
                self.send(Command::Seek(d, 0.0));
            }
            Tap::Pause => {
                let Some(g) = &mut k.sing else { return };
                g.paused = !g.paused;
                let (d, play, started) = (g.deck, !g.paused, g.started);
                if started {
                    self.send(Command::Play(d, play));
                }
            }
            Tap::QueueEntry(i) | Tap::SingEntry(i) => {
                let Some(e) = self.entries.get(i as usize).cloned() else { return };
                let turn = Turn { song: Song::Entry(e), singers: (0..k.singers.len()).collect() };
                if matches!(t, Tap::SingEntry(_)) {
                    k.queue.insert(0, turn);
                    self.karaoke_start(0);
                } else {
                    k.queue.push(turn);
                }
            }
            Tap::SingFile(n) => {
                let Some(f) = k.files.get(usize::from(n)).cloned() else { return };
                k.queue.insert(0, Turn { song: Song::File(f), singers: (0..k.singers.len()).collect() });
                self.karaoke_start(0);
            }
            Tap::Again => {
                let Some(turn) = k.last.clone() else { return };
                k.results.clear();
                k.queue.insert(0, turn);
                self.karaoke_start(0);
            }
            Tap::Guide => {
                k.guide = !k.guide;
                self.karaoke_apply();
            }
            Tap::VoiceOnly => k.voice_only = !k.voice_only,
            Tap::Calibrate => self.karaoke_calibrate(),
            Tap::Room => {
                if k.room.take().is_some() {
                    k.phones.clear();
                    for g in &mut k.singers {
                        if matches!(g.input, Input::Phone(_)) {
                            g.input = Input::Mic(String::new());
                        }
                    }
                } else {
                    match lan::Room::open(lan::PORT) {
                        Ok(r) => k.room = Some(r),
                        Err(e) => k.note = Some(e),
                    }
                }
            }
            Tap::BeMic => {
                if k.mic.take().is_some() || k.mic_finding.take().is_some() {
                    return;
                }
                if !mic_allowed() {
                    k.note = Some("The microphone is not allowed".into());
                    return;
                }
                let name = k.singers.first().map_or_else(|| "Phone".to_string(), |g| g.name.clone());
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let found = lan::find_room(std::time::Duration::from_secs(6))
                        .ok_or_else(|| "No karaoke room found on this network".to_string())
                        .and_then(|room| lan::Mic::start(room, name, ""));
                    let _ = tx.send(found);
                });
                k.mic_finding = Some(rx);
            }
            Tap::QueuePlaying => {
                let d = (0..2).find(|&d| self.telemetry.decks[d].playing && self.decks[d].loaded.is_some());
                let d = d.or_else(|| [self.focus.min(1), 0, 1].into_iter().find(|&d| self.decks[d].loaded.is_some()));
                let Some(entry) = d.and_then(|d| self.decks[d].loaded.as_ref()).map(|l| l.entry.clone()) else {
                    self.games.karaoke.note = Some("Load a song on a deck first".into());
                    return;
                };
                let k = &mut self.games.karaoke;
                k.queue.push(Turn { song: Song::Entry(entry), singers: (0..k.singers.len()).collect() });
            }
            Tap::QueueFile(n) => {
                let Some(f) = k.files.get(usize::from(n)).cloned() else { return };
                k.queue.push(Turn { song: Song::File(f), singers: (0..k.singers.len()).collect() });
            }
            Tap::Scroll => {}
            Tap::SingHit(n) => {
                let i = usize::from(n);
                let Some(h) = self.hub.apart.hits.get(i).cloned() else { return };
                let sv = self.hub.apart.from.get(i).copied().unwrap_or(self.hub.service);
                for d in 0..2 {
                    if self.telemetry.decks[d].playing {
                        self.send(Command::Play(d, false));
                    }
                }
                crate::log::note(&format!("karaoke: getting \"{}\" from {} to sing", h.title, sv.title()));
                let k = &mut self.games.karaoke;
                k.fetch = Some((h.id.clone(), h.title.clone(), self.decks[DECK].load_number));
                k.note = Some(format!("Getting \"{}\"...", h.title));
                self.hub.fetch_hit(&h, sv, DECK);
            }
            Tap::MicCheck => {
                if k.check.take().is_some() {
                    crate::log::note("karaoke: the microphone check closed");
                    return;
                }
                crate::log::note("karaoke: the microphone check opened");
                k.check = Some(karaoke::MicCheck::new());
                self.karaoke_check_open();
            }
            Tap::SetFx(which, n) => {
                let v = f32::from(n.min(20)) / 20.0;
                match which {
                    Slider::Reverb => k.fx.reverb = v,
                    Slider::Echo => k.fx.echo = v,
                    Slider::Gain(i) => {
                        let gain = f32::from(n) * karaoke::MOST_GAIN / karaoke::GAIN_STEPS as f32;
                        let Some(g) = k.singers.get_mut(usize::from(i)) else { return };
                        g.gain = gain.min(karaoke::MOST_GAIN);
                        let gain = g.gain;
                        for part in k.sing.iter_mut().flat_map(|g| &mut g.parts) {
                            if part.singer == usize::from(i) {
                                part.gain = gain;
                            }
                        }
                    }
                    Slider::Monitor => k.levels.monitor = v,
                    Slider::Music => {
                        k.levels.music = v;
                        self.karaoke_apply();
                    }
                    Slider::Vocal => {
                        k.levels.vocal = v;
                        k.guide = v > 0.0;
                        self.karaoke_apply();
                    }
                    _ => k.fx.tune = v,
                }
                kept::write(&self.games.karaoke);
            }
            Tap::Hear => {
                k.hear = !k.hear;
                let (hear, out) = (k.hear, self.out_rate);
                if let Some(g) = &mut k.sing {
                    for (seat, part) in g.parts.iter_mut().enumerate() {
                        if let Some(l) = &part.line {
                            l.monitor(hear.then(|| Monitor::open(seat, part.rate, out)));
                        }
                    }
                }
                kept::write(k);
            }
            Tap::Unqueue(i) => {
                if usize::from(i) < k.queue.len() {
                    k.queue.remove(usize::from(i));
                }
            }
            Tap::Sing(i) => self.karaoke_start(usize::from(i)),
            // A song left before it played has nothing to score.
            Tap::Stop if k.sing.as_ref().is_some_and(|g| g.started) => self.karaoke_end(true),
            Tap::Stop | Tap::Cancel => self.karaoke_cancel(),
            Tap::Original => {
                let Some(g) = &self.games.karaoke.sing else { return };
                if matches!(g.lead, Lead::Stuck(_)) {
                    crate::log::note(&format!("karaoke: \"{}\" sung with its own voice in", g.title));
                    self.karaoke_look();
                    self.karaoke_count_in();
                }
            }
            Tap::Done => k.results.clear(),
            // Pressed and dragged with the finger's place (see `karaoke_slide`).
            Tap::Slide(_) => {}
        }
    }

    /// A slider under a finger at `x`: set to the stop beneath it, sent on only when that changes.
    pub(crate) fn karaoke_slide(&mut self, which: Slider, x: f32) {
        let t = super::Target::Games(games::Tap::Karaoke(Tap::Slide(which)));
        let Some(r) = self.hits.iter().rev().find(|h| h.target == t).map(|h| h.rect) else { return };
        let to = karaoke::look::slid_to(r, which.steps(), x);
        if to != which.now(&self.games.karaoke) {
            self.karaoke_tap(which.set(to));
        }
    }

    /// A singer's new name, typed in the name window.
    pub(super) fn karaoke_named(&mut self, i: usize, name: &str) {
        if let Some(g) = self.games.karaoke.singers.get_mut(i) {
            g.name = name.chars().take(24).collect();
        }
    }

    /// Times sound out and back in through the microphone, as the outputs are timed.
    fn karaoke_calibrate(&mut self) {
        let Some(c) = &self.control else { return };
        if self.games.karaoke.calibrating.is_some() || !mic_allowed() {
            return;
        }
        let back = (!c.mic_on()).then(crate::settings::mic_device);
        if back.is_some() {
            c.set_mic(Some(String::new()));
        }
        c.calibrate(1);
        self.games.karaoke.calibrating = Some((std::time::Instant::now(), back));
    }

    /// Puts turn `i` on the deck: its song loaded, the voice taken out, and each singer's microphone opened.
    fn karaoke_start(&mut self, i: usize) {
        if i >= self.games.karaoke.queue.len() || self.games.karaoke.sing.is_some() {
            return;
        }
        if self.games.karaoke.singers.is_empty() {
            self.games.karaoke.note = Some("Add a singer first".into());
            return;
        }
        if !mic_granted() {
            crate::log::note("karaoke: the microphone is not allowed yet; asking for it before singing");
            ask_mic();
            self.games.karaoke.mic_wait = Some((i, crate::clock::now()));
            self.games.karaoke.note = Some("Allow the microphone: the song starts as soon as it is allowed".into());
            return;
        }
        self.games.karaoke.mic_wait = None;
        let turn = self.games.karaoke.queue.remove(i);
        self.games.karaoke.results.clear();
        let k = &mut self.games.karaoke;
        k.recent.retain(|r| r.title() != turn.song.title());
        k.recent.insert(0, turn.song.clone());
        k.recent.truncate(12);
        k.last = Some(turn.clone());
        if self.auto.is_some() {
            self.toggle_auto();
        }
        for d in 0..2 {
            if self.telemetry.decks[d].playing {
                self.send(Command::Play(d, false));
            }
        }
        let (entry, lines, words) = match &turn.song {
            Song::Entry(e) => (e.clone(), Vec::new(), Vec::new()),
            Song::File(f) => {
                let folder = f.audio.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                let e = crate::library::file(f.audio.clone(), &f.song.title, &f.song.artist, &folder);
                (e, f.song.parts.clone(), Vec::new())
            }
        };
        let same = self.decks[DECK].loaded.as_ref().is_some_and(|l| entry_key(&l.entry) == entry_key(&entry))
            || self.decks[DECK].loading
                && self.decks[DECK].asked.as_ref().is_some_and(|a| entry_key(a) == entry_key(&entry));
        if !same {
            self.decks[DECK].loading = true;
            self.decks[DECK].load_number += 1;
            if let Source::File(p) = &entry.source {
                crate::lyrics::want(DECK, p);
            }
            self.load_entry(Job::Deck(DECK, self.decks[DECK].load_number), entry);
        }
        let out = self.out_rate;
        let k = &mut self.games.karaoke;
        let parts_of = Karaoke::parts_of(&turn.song, turn.singers.len());
        let mut parts = Vec::new();
        let mut failed = Vec::new();
        for (seat, &s) in turn.singers.iter().enumerate() {
            let Some(g) = k.singers.get(s) else { continue };
            let opened = match &g.input {
                Input::Mic(d) => Voice::open(d),
                Input::Phone(p) => match k.phones.iter().position(|v| v.name == *p) {
                    Some(n) => Ok(k.phones.remove(n)),
                    None => Err(format!("{p} is not connected")),
                },
            };
            match &opened {
                Ok(v) => {
                    crate::log::note(&format!("karaoke: {}'s voice comes from {} at {} Hz", g.name, v.name, v.rate))
                }
                Err(e) => crate::log::note(&format!("karaoke: {}'s microphone would not open: {e}", g.name)),
            }
            let voice = opened.map_err(|e| failed.push(format!("{}: {e}", g.name))).ok();
            let rate = voice.as_ref().map_or(48_000, |v| v.rate);
            let part = parts_of[seat];
            let lines = lines.get(part).cloned().unwrap_or_default();
            let knobs =
                Knobs { at: 0.0, speed: 1.0, gain: g.gain, fx: k.fx, monitor: k.levels.monitor, started: false };
            let monitor = k.hear.then(|| Monitor::open(seat, rate, out));
            let line = voice.map(|v| ear::Line::spawn(Ear::new(g.name.clone(), rate, monitor, knobs), v));
            parts.push(Part {
                name: g.name.clone(),
                singer: s,
                gain: g.gain,
                colour: COLOURS[s % COLOURS.len()],
                part,
                scorer: Scorer::new(lines, k.level),
                line,
                rate,
                trail: Default::default(),
                level: 0.0,
                streak: 0,
                best: 0,
                note_sum: ((usize::MAX, 0), 0.0, 0),
                line_sum: (usize::MAX, 0.0, 0),
                rated: None,
                heard: (false, false),
            });
        }
        k.note = (!failed.is_empty()).then(|| failed.join("; "));
        let mut drawn: Vec<Vec<Line>> = lines;
        if drawn.is_empty() {
            drawn.push(Vec::new());
        }
        let from_file = matches!(turn.song, Song::File(_));
        let status = if from_file { "" } else { "Taking the voice out..." };
        let (title, artist) = turn.song.names();
        k.sing = Some(Sing {
            deck: DECK,
            title,
            artist,
            paused: false,
            mids: [0.0; 2],
            parts,
            lines: drawn,
            melody: None,
            reading: Arc::default(),
            words,
            notes: None,
            lyric_mark: (0, 0, 0),
            words_are: if from_file { karaoke::Words::Timed } else { karaoke::Words::Finding },
            looked: None,
            status: status.into(),
            started: false,
            at: 0.0,
            idle: 0,
            lead: Lead::Getting { asked: None, split: 0.0, out: None },
            from_file,
        });
    }

    /// Sends the singer's key, tempo and the voice taken out (or kept faintly) to the deck.
    fn karaoke_apply(&mut self) {
        let Some(g) = &self.games.karaoke.sing else { return };
        let k = &self.games.karaoke;
        let (d, key, tempo, vocal) = (g.deck, k.key, k.tempo, guide_level(k));
        let speed = f64::from(tempo) * TEMPO_STEP;
        self.decks[d].semitones = key;
        self.send(Command::Key(d, f32::from(key)));
        self.decks[d].key_lock = true;
        self.send(Command::KeyLock(d, true));
        self.decks[d].rate = (speed / self.settings.rate_range().max(0.01)) as f32;
        self.send(Command::Rate(d, speed));
        self.send(Command::StemLevel(d, VOCAL, vocal));
        let music = self.games.karaoke.levels.music;
        self.send(Command::Volume(d, music * music));
        if let Some(g) = &mut self.games.karaoke.sing {
            for part in &mut g.parts {
                part.scorer.key = i32::from(key);
            }
        }
    }

    /// Ends the song being sung: when `scored`, each singer's take saved and their scores shown.
    fn karaoke_end(&mut self, scored: bool) {
        let Some(g) = self.games.karaoke.sing.take() else { return };
        self.send(Command::Play(g.deck, false));
        // Every stem back to the user's own strength, their own mutes kept.
        self.send_stem_levels(g.deck);
        self.send(Command::Volume(g.deck, self.decks[g.deck].volume * self.decks[g.deck].volume));
        let dir = crate::library::recordings_dir().map(|d| d.join("Karaoke"));
        let k = &self.games.karaoke;
        let song = self.control.as_deref().and_then(|c| c.deck_audio(g.deck)).filter(|_| !k.voice_only);
        let keep = !k.no_takes && scored;
        let (lag, vocal, music) = (k.delay, guide_level(k), k.levels.music);
        let mut results = Vec::new();
        for part in g.parts {
            let ear::Kept { voice, take, marks } =
                part.line.map_or(ear::Kept { voice: None, take: Vec::new(), marks: Vec::new() }, ear::Line::end);
            let rate = part.rate;
            let saved = dir.as_ref().filter(|_| keep && take.len() > rate as usize).map(|dir| {
                let format = crate::settings::format_of(&self.settings, crate::settings::Opt::SongFormat);
                let path = dir.join(voice::take_name(&part.name, &g.title, format));
                let (to, song) = (path.clone(), song.clone());
                // Encoding a whole song takes a while: off the screen's thread.
                std::thread::spawn(move || {
                    let under = song.map(|a| {
                        let mut under = backing(&a, &marks, take.len(), rate, lag, vocal);
                        under.iter_mut().flatten().for_each(|v| *v *= music * music);
                        under
                    });
                    let _ = voice::save_take(&to, &take, under.as_deref(), rate, format);
                });
                path
            });
            results.push(Score { name: part.name, colour: part.colour, totals: part.scorer.totals(), saved });
            // A phone's voice goes back to wait for the next song.
            if let Some(v) = voice.filter(|_| self.games.karaoke.room.is_some())
                && self.games.karaoke.singers.iter().any(|s| s.input == Input::Phone(v.name.clone()))
            {
                self.games.karaoke.phones.push(v);
            }
        }
        if scored {
            self.games.karaoke.results = results;
            self.games.karaoke.results_at = self.games.karaoke.frame;
        }
    }

    /// Leaves a song before it plays: its download called off, the deck stopped, nothing scored.
    fn karaoke_cancel(&mut self) {
        let k = &mut self.games.karaoke;
        k.note = None;
        if let Some((id, title, _)) = k.fetch.take() {
            crate::log::note(&format!("karaoke: getting \"{title}\" called off"));
            if let Some(n) = self.hub.fetching.iter().position(|f| f.0 == id) {
                self.hub.stop(n);
            }
        }
        if let Some(g) = &self.games.karaoke.sing {
            crate::log::note(&format!("karaoke: \"{}\" left before it played", g.title));
        }
        self.karaoke_end(false);
    }

    /// Karaoke's turn each frame: phones joining, the calibration's end, and the song being sung.
    pub(crate) fn games_tick(&mut self) {
        let k = &mut self.games.karaoke;
        if let Some(rx) = &k.scan
            && let Ok(files) = rx.try_recv()
        {
            (k.files, k.files_scanned, k.scan) = (files, true, None);
        }
        if let Some(rx) = &k.listing
            && let Ok(mics) = rx.try_recv()
        {
            (k.microphones, k.listing) = (mics, None);
        }
        if let Some(room) = &k.room {
            for v in room.joined() {
                if !k.singers.iter().any(|s| s.input == Input::Phone(v.name.clone())) && k.singers.len() < COLOURS.len()
                {
                    k.seat(v.name.clone(), Input::Phone(v.name.clone()));
                }
                k.phones.push(v);
            }
        }
        if let Some(rx) = &k.mic_finding
            && let Ok(found) = rx.try_recv()
        {
            k.mic_finding = None;
            match found {
                Ok(m) => k.mic = Some(m),
                Err(e) => k.note = Some(e),
            }
        }
        // The phones' queues are emptied while they wait, so a song starts with their voice of now.
        let mut spare = Vec::new();
        for v in &mut k.phones {
            v.take(&mut spare);
            spare.clear();
        }
        self.karaoke_calibrate_tick();
        self.karaoke_mic_wait_tick();
        self.karaoke_search_tick();
        self.karaoke_fetch_tick();
        self.karaoke_check_tick();
        self.karaoke_sing_tick();
    }

    /// The words typed on the home page asked of every streaming service once they rest a moment.
    fn karaoke_search_tick(&mut self) {
        let k = &mut self.games.karaoke;
        if self.games.open.is_none() || k.sing.is_some() {
            return;
        }
        let q = self.query.trim();
        if q != k.typed.0 {
            k.typed = (q.to_string(), k.frame);
            return;
        }
        if q.len() < 2 || q == k.asked || k.frame.saturating_sub(k.typed.1) < 20 {
            return;
        }
        k.asked = q.to_string();
        crate::log::note(&format!("karaoke: searching every service for \"{q}\""));
        self.hub.search_apart(q);
    }

    /// A streamed song fetched to sing: sung once it is on the deck, or a word when it would not come.
    fn karaoke_fetch_tick(&mut self) {
        let Some((id, title, n)) = self.games.karaoke.fetch.clone() else { return };
        if self.decks[DECK].load_number != n
            && let Some(e) = self.decks[DECK].asked.clone()
        {
            crate::log::note(&format!("karaoke: \"{title}\" came; singing it"));
            let k = &mut self.games.karaoke;
            (k.fetch, k.note) = (None, None);
            k.queue.insert(0, Turn { song: Song::Entry(e), singers: (0..k.singers.len()).collect() });
            self.karaoke_start(0);
        } else if !self.hub.fetching.iter().any(|f| f.0 == id) {
            crate::log::note(&format!("karaoke: \"{title}\" would not come"));
            self.games.karaoke.fetch = None;
            self.games.karaoke.note = Some(format!("Could not get \"{title}\"; try another"));
        }
    }

    /// A song waiting for the microphone begins once it is allowed, or is given up with a word on how to allow it.
    fn karaoke_mic_wait_tick(&mut self) {
        let Some((i, since)) = self.games.karaoke.mic_wait else { return };
        if mic_granted() {
            crate::log::note("karaoke: the microphone was allowed");
            self.games.karaoke.note = None;
            self.karaoke_start(i);
        } else if crate::clock::now().saturating_duration_since(since).as_secs() >= 30 {
            crate::log::note("karaoke: the microphone was not allowed");
            self.games.karaoke.mic_wait = None;
            self.games.karaoke.note = Some(DENIED.into());
        }
    }

    /// Opens the first singer's microphone for the check, asking for it first where it is not allowed.
    fn karaoke_check_open(&mut self) {
        let k = &mut self.games.karaoke;
        let device = match k.singers.first().map(|g| &g.input) {
            Some(Input::Mic(d)) => d.clone(),
            _ => String::new(),
        };
        let Some(c) = &mut k.check else { return };
        if !mic_granted() {
            if !c.asking {
                crate::log::note("karaoke: asking for the microphone for the check");
                (c.asking, c.since) = (true, crate::clock::now());
                ask_mic();
            }
            c.error = Some("Allow DJ Sugar to use the microphone".into());
            return;
        }
        match Voice::open(&device) {
            Ok(v) => {
                crate::log::note(&format!("karaoke: the check hears {} at {} Hz", v.name, v.rate));
                (c.live, c.since, c.error) = (Live::new(v.rate), crate::clock::now(), None);
                c.voice = Some(v);
            }
            Err(e) => {
                crate::log::note(&format!("karaoke: the check's microphone would not open: {e}"));
                c.error = Some(e);
            }
        }
    }

    /// The check's turn: the permission come, or the voice's level and note; a word when nothing comes in.
    fn karaoke_check_tick(&mut self) {
        let frame = self.games.karaoke.frame;
        let Some(c) = &mut self.games.karaoke.check else { return };
        let waited = crate::clock::now().saturating_duration_since(c.since).as_secs();
        if c.voice.is_none() {
            if c.asking && mic_granted() {
                c.asking = false;
                crate::log::note("karaoke: the microphone was allowed for the check");
                self.karaoke_check_open();
            } else if c.asking && waited >= 20 {
                c.asking = false;
                crate::log::note("karaoke: the microphone was not allowed for the check");
                c.error = Some(DENIED.into());
            }
            return;
        }
        let Some(v) = &mut c.voice else { return };
        c.raw.clear();
        v.take(&mut c.raw);
        if c.samples == 0 && !c.raw.is_empty() {
            crate::log::note("karaoke: the check's microphone sends sound");
        }
        c.samples += c.raw.len() as u64;
        let (mut level, mut pitch) = (c.level * 0.85, None);
        c.live.push(&c.raw, |_, p, l| {
            level = level.max(l);
            pitch = p.or(pitch);
        });
        c.level = level;
        if let Some(m) = pitch {
            c.pitch = Some((m, frame));
        }
        if c.samples == 0 && waited >= 3 && c.error.is_none() {
            crate::log::note("karaoke: the check's microphone opened but sends no sound");
            c.error = Some("The microphone opened but no sound comes from it".into());
        } else if c.samples > 0 && c.error.is_some() {
            c.error = None;
        }
    }

    fn karaoke_calibrate_tick(&mut self) {
        let Some((since, _)) = &self.games.karaoke.calibrating else { return };
        let wait = djsugar_engine::round_trip_listen(1) + 0.6;
        if since.elapsed().as_secs_f64() < wait && djsugar_engine::calibrating() > 0 {
            return;
        }
        let Some((_, back)) = self.games.karaoke.calibrating.take() else { return };
        if let (Some(back), Some(c)) = (back, &self.control) {
            c.set_mic(back);
        }
        // The main output's hold-back is in what was heard; the singer hears the music before it.
        let held = self.outs.first().map_or(0.0, |o| o.hold);
        match djsugar_engine::calibration(f64::from(self.out_rate.max(1))).first().copied().flatten() {
            Some(found) => self.games.karaoke.delay = (found - held).clamp(0.0, 0.8),
            None => self.games.karaoke.note = Some("The microphone did not hear the clicks".into()),
        }
    }

    fn karaoke_sing_tick(&mut self) {
        let Some(g) = &self.games.karaoke.sing else { return };
        let d = g.deck;
        if !g.started {
            return self.karaoke_lead_tick();
        }
        self.karaoke_words_tick();
        let Some(g) = &mut self.games.karaoke.sing else { return };
        let at = self.decks[d].seconds(self.telemetry.decks[d].position);
        let speed = 1.0 + f64::from(self.games.karaoke.tempo) * TEMPO_STEP;
        let (delay, fx, monitor) = (self.games.karaoke.delay, self.games.karaoke.fx, self.games.karaoke.levels.monitor);
        g.at = at;
        let mut frames = Vec::new();
        let rated: Vec<Option<(f64, u8)>> = g.parts.iter().map(|p| p.rated).collect();
        for part in &mut g.parts {
            let Some(l) = &part.line else { continue };
            l.knobs(Knobs { at, speed, gain: part.gain, fx, monitor, started: true });
            frames.extend(l.heard());
            scored(part, &frames, at, delay);
            frames.clear();
        }
        // A line sung great bursts the sparks; the chorus coming in sends smoke, both as auto cues.
        let now = crate::clock::now();
        if g.parts.iter().zip(&rated).any(|(p, was)| p.rated != *was && p.rated.is_some_and(|r| r.1 == 0)) {
            self.lights.sfx.cue(crate::sfx::Cue::Great, now);
        }
        let secs =
            self.telemetry.decks[d].position / f64::from(self.decks[d].loaded.as_ref().map_or(1, |l| l.rate.max(1)));
        let chorus = self.decks[d].loaded.as_ref().and_then(|l| l.phrases.iter().rev().find(|ph| ph.start <= secs));
        let chorus = chorus.is_some_and(|ph| ph.kind == djsugar_engine::phrases::PhraseKind::Chorus);
        if chorus && !self.lights.sfx.chorus {
            self.lights.sfx.cue(crate::sfx::Cue::Chorus, now);
        }
        self.lights.sfx.chorus = chorus;
        // Over when the deck has stood still a while after playing, at the end or stopped from elsewhere.
        g.idle = if self.telemetry.decks[d].playing || g.paused { 0 } else { g.idle + 1 };
        if g.idle > STILL {
            self.karaoke_end(true);
        }
    }

    /// A song before it plays: its deck loaded, its voice taken out and its words timed, then counted in.
    /// The microphones are open all along, their meters moving, but nothing is heard until the count ends.
    fn karaoke_lead_tick(&mut self) {
        let fx = self.games.karaoke.fx;
        let Some(g) = &mut self.games.karaoke.sing else { return };
        for part in &mut g.parts {
            let Some(l) = &part.line else { continue };
            l.knobs(Knobs { at: 0.0, speed: 1.0, gain: part.gain, fx, monitor: 0.0, started: false });
            for h in l.heard() {
                part.heard.0 = true;
                part.level = part.level * 0.8 + h.level * 0.2;
            }
        }
        let d = g.deck;
        if let Lead::Counting { from, beat, .. } = g.lead {
            if crate::clock::elapsed(from).as_secs_f64() >= beat * f64::from(COUNT) {
                self.karaoke_begin();
            }
            return;
        }
        if self.decks[d].loading || self.decks[d].loaded.is_none() {
            return;
        }
        self.karaoke_words_tick();
        let audio = self.control.as_deref().and_then(|c| c.deck_audio(d));
        let audio = audio.or_else(|| self.decks[d].loaded.as_ref().and_then(|l| l.sound.clone()));
        let split = audio.as_deref().map_or(Some(0.0), voice_out);
        let Some(g) = &mut self.games.karaoke.sing else { return };
        let words_timing = g.words_are == karaoke::Words::Timing;
        let (split, no_voice) = (split.unwrap_or(0.0), split.is_none());
        let now = crate::clock::now();
        let (asked, out) = match g.lead {
            Lead::Getting { ref mut asked, split: ref mut was, ref mut out } => {
                *was = split;
                (asked, out)
            }
            // Stuck, the voice may still come out while the singers choose: then they are counted in.
            Lead::Stuck(_) if split >= 1.0 => {
                g.lead = Lead::Getting { asked: Some(now), split, out: None };
                return;
            }
            _ => return,
        };
        let asked_at = *asked.get_or_insert_with(|| {
            djsugar_engine::separation::ask(d);
            crate::log::note(&format!("karaoke: taking the voice out of \"{}\"", g.title));
            now
        });
        if split < 1.0 {
            let failed = no_voice || djsugar_engine::separation::failed(d);
            let waited = now.saturating_duration_since(asked_at).as_secs_f64();
            if failed || waited > STEMS_WAIT {
                let why = if failed {
                    "The voice could not be taken out of this song.".to_string()
                } else {
                    format!("Taking the voice out is slow here: {:.0}% after a minute.", split * 100.0)
                };
                crate::log::note(&format!("karaoke: \"{}\" stuck: {why}", g.title));
                g.lead = Lead::Stuck(why);
            }
            return;
        }
        let out_at = match *out {
            Some(t) => t,
            None => {
                *out = Some(now);
                crate::log::note(&format!("karaoke: the voice of \"{}\" is out", g.title));
                self.karaoke_look();
                now
            }
        };
        // Words being timed and the tune being read are waited for a while, so the first line shows where it is sung.
        let reading = self.games.karaoke.sing.as_ref().is_some_and(|g| g.melody.is_some());
        if (words_timing || reading) && now.saturating_duration_since(out_at).as_secs_f64() < WORDS_WAIT {
            return;
        }
        self.karaoke_count_in();
    }

    /// The melody worked out from the vocal stem and the words looked up and timed, once, off the screen's thread.
    fn karaoke_look(&mut self) {
        let Some(g) = &mut self.games.karaoke.sing else { return };
        if g.looked.is_some() {
            return;
        }
        g.looked = Some(crate::clock::now());
        let d = g.deck;
        if g.from_file {
            return;
        }
        g.status = "Reading the tune...".into();
        let audio = self.control.as_deref().and_then(|c| c.deck_audio(d));
        if let Some(l) = &self.decks[d].loaded
            && let Source::File(path) = &l.entry.source
        {
            let ((tell, took), at): (_, Arc<std::path::Path>) = (channel(), path.clone());
            let audio = audio.or_else(|| l.sound.clone());
            let reading = g.reading.clone();
            std::thread::spawn(move || {
                let mut said = |p: f32| reading.store((p * 100.0) as u8, Ordering::Relaxed);
                let _ = tell.send(melody::of_track(&at, audio.as_deref(), &mut said));
            });
            g.melody = Some(took);
            // Where the load does not look the words up and time them by ear itself, karaoke does.
            let online = self.settings.on(crate::settings::Opt::LyricsOnline);
            let ear = self.settings.on(crate::settings::Opt::LyricsByEar);
            if !(online && ear) && l.lyrics.lines.iter().all(|w| w.start.is_none()) {
                crate::log::note(&format!("karaoke: looking up and timing the words of \"{}\"", l.entry.title));
                let secs = l.frames as f64 / f64::from(l.rate.max(1));
                let (tx, p, e, kept) = (self.jobs.0.clone(), path.clone(), l.entry.clone(), l.lyrics.lines.clone());
                std::thread::spawn(move || super::words(d, &p, &e, secs, kept, (true, true), &tx));
            }
        }
    }

    /// The count in begins: a number on each beat of the song's tempo, or each second when it is not known.
    fn karaoke_count_in(&mut self) {
        let Some(g) = &self.games.karaoke.sing else { return };
        let d = g.deck;
        let speed = 1.0 + f64::from(self.games.karaoke.tempo) * TEMPO_STEP;
        let bpm = self.decks[d].loaded.as_ref().and_then(|l| l.grid.as_ref()).map(|g| g.bpm * speed);
        let beat = bpm.filter(|b| b.is_finite() && *b > 30.0).map_or(1.0, |b| count_beat(60.0 / b));
        let start = first_sung(g).filter(|&t| t > INTRO).map_or(0.0, |t| t - LEAD_IN);
        crate::log::note(&format!("karaoke: counting \"{}\" in, {beat:.2} s a number, from {start:.1} s", g.title));
        self.send(Command::Seek(d, start));
        self.karaoke_apply();
        if let Some(g) = &mut self.games.karaoke.sing {
            g.at = start;
            g.lead = Lead::Counting { from: crate::clock::now(), beat, start };
        }
    }

    /// Counted in: the song plays from where the count put it.
    fn karaoke_begin(&mut self) {
        let Some(g) = &mut self.games.karaoke.sing else { return };
        g.started = true;
        let (d, play) = (g.deck, !g.paused);
        self.send(Command::Play(d, play));
    }

    /// The melody once found, and lyrics as they come (looked up, then timed to the voice): laid out again
    /// each time they change.
    fn karaoke_words_tick(&mut self) {
        let Some(g) = &mut self.games.karaoke.sing else { return };
        if let Some(rx) = &g.melody
            && let Ok(found) = rx.try_recv()
        {
            g.melody = None;
            match found {
                Ok(tune) => {
                    let (n, cents) = (tune.notes.len(), tune.tuning * 100.0);
                    crate::log::note(&format!(
                        "karaoke: the tune of \"{}\" read, {n} notes, {cents:+.0} cents",
                        g.title
                    ));
                    g.notes = Some(tune);
                }
                // No stems to read the melody from: the words alone, scored for rhythm.
                Err(why) => {
                    crate::log::note(&format!("karaoke: no melody for \"{}\": {why}", g.title));
                    g.status = why;
                }
            }
            if g.notes.is_some() {
                g.status.clear();
            }
            relay(g);
        }
        if g.from_file {
            return;
        }
        let Some(l) = &self.decks[g.deck].loaded else { return };
        let mark = karaoke::lyric_mark(&l.lyrics.lines);
        if mark != g.lyric_mark {
            g.lyric_mark = mark;
            let secs = l.frames as f64 / f64::from(l.rate.max(1));
            g.words = karaoke::words_of(&l.lyrics.lines, secs);
            g.words_are = match (mark.0, mark.1) {
                (0, _) => karaoke::Words::Finding,
                (_, 0) => karaoke::Words::Timing,
                _ => karaoke::Words::Timed,
            };
            crate::log::note(&format!("karaoke: words of \"{}\": {} lines, {} timed", g.title, mark.0, mark.1));
            relay(g);
        }
        let late = g.looked.is_some_and(|t| crate::clock::now().saturating_duration_since(t).as_secs() > 40);
        if g.words_are == karaoke::Words::Finding && late {
            crate::log::note(&format!("karaoke: no words found for \"{}\"", g.title));
            g.words_are = karaoke::Words::None;
        }
    }

    /// Whether a song is being counted in: each number moves every refresh.
    pub(crate) fn karaoke_counting(&self) -> bool {
        self.games.karaoke.sing.as_ref().is_some_and(|g| !g.started && matches!(g.lead, Lead::Counting { .. }))
    }

    /// Whether karaoke has something moving to draw.
    pub(crate) fn games_moving(&self) -> bool {
        let k = &self.games.karaoke;
        self.view == super::View::Games
            && (k.sing.is_some()
                || k.calibrating.is_some()
                || k.mic_finding.is_some()
                || k.check.is_some()
                || k.mic_wait.is_some()
                || k.scroll.moving()
                || self.games.springs.moving()
                || crate::listen::covers_coming(self))
    }
}

/// How much of the song's voice is out, 0 to 1; None when its stems are whole but have none to take out.
fn voice_out(a: &djsugar_engine::Audio) -> Option<f32> {
    let Some(s) = a.stems() else { return Some(0.0) };
    if s.is_complete() {
        return (s.count() > VOCAL).then_some(1.0);
    }
    Some((s.decoded() as f32 / a.len().max(1) as f32).min(0.99))
}

/// A count in's beat: the song's own, doubled while too quick to read a number on.
fn count_beat(beat: f64) -> f64 {
    let mut b = beat;
    while b < SLOWEST_COUNT {
        b *= 2.0;
    }
    b
}

/// Seconds into the song its first line is sung, from the notes or else the timed words.
fn first_sung(g: &Sing) -> Option<f64> {
    let line = g.lines.iter().flatten().find(|l| !l.notes.is_empty()).map(Line::start);
    line.or_else(|| g.words.iter().flatten().next().map(|w| w.0))
}

/// The song's own voice as heard: its slider while the guide is on, gone when it is off.
fn guide_level(k: &Karaoke) -> f32 {
    if k.guide { k.levels.vocal.clamp(0.0, 1.0) } else { 0.0 }
}

/// The song under a take of `len` samples at `rate`: its voice at `vocal`, read where the deck was as each batch of
/// voice came in (`marks`), `lag` seconds earlier for the trip out and back, resampled to `rate`.
fn backing(
    audio: &djsugar_engine::Audio,
    marks: &[(usize, f64, f64)],
    len: usize,
    rate: u32,
    lag: f64,
    vocal: f32,
) -> Vec<[f32; 2]> {
    let stems = audio.stems().filter(|s| s.count() > VOCAL && s.decoded() >= audio.len());
    let mut gains = [1.0; djsugar_engine::stems::MAX_STEMS];
    gains[VOCAL] = vocal;
    let at = |i: usize| match stems {
        Some(st) => st.mix(i, &gains, || audio.frame(i)),
        None => audio.frame(i),
    };
    let (src, last) = (f64::from(audio.sample_rate), audio.len().saturating_sub(2));
    let mut out = Vec::with_capacity(len);
    // Each run at one speed is laid on a straight line, its start the median of the marks, so no jitter is heard.
    let mut n = 0;
    while n < marks.len() {
        let speed = marks[n].2;
        let end = marks[n..].iter().position(|m| m.2 != speed).map_or(marks.len(), |e| n + e);
        let mut starts: Vec<f64> = marks[n..end].iter().map(|m| m.1 - m.0 as f64 / f64::from(rate) * speed).collect();
        starts.sort_by(f64::total_cmp);
        let start = starts[starts.len() / 2] - lag;
        let upto = if end == marks.len() { len } else { marks[end - 1].0.min(len) };
        for i in out.len()..upto {
            let pos = (start + i as f64 / f64::from(rate) * speed) * src;
            let f = if pos < 0.0 || pos as usize >= last {
                [0.0; 2]
            } else {
                let (j, t) = (pos as usize, pos.fract() as f32);
                let (a, b) = (at(j), at(j + 1));
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            };
            out.push(f);
        }
        n = end;
    }
    out.resize(len, [0.0; 2]);
    out
}

/// The frames a singer's ear read, scored and drawn at song seconds `at`, `delay` behind for the trip out.
fn scored(part: &mut Part, frames: &[Heard], at: f64, delay: f64) {
    for h in frames {
        part.heard = (true, part.heard.1 || h.pitch.is_some());
        let (t, pitch) = (h.at - h.speed * (h.behind + delay), h.pitch);
        part.level = part.level * 0.8 + h.level * 0.2;
        match (part.scorer.frame(t, pitch), pitch) {
            (Some(j), _) => {
                part.trail.push_back((t, j.shown, j.credit));
                judged(part, &j, at);
            }
            // Off the notes (or with no melody yet) the voice is still drawn and read out as sung.
            (None, Some(m)) => part.trail.push_back((t, m, 0.0)),
            (None, None) => {}
        }
    }
    while part.trail.front().is_some_and(|f| f.0 < at - karaoke::TRAIL) {
        part.trail.pop_front();
    }
}

/// A frame judged: the streak of notes sung well, and the rating of each line as it ends.
fn judged(part: &mut Part, j: &djsugar_engine::karaoke::score::Judged, at: f64) {
    if part.note_sum.0 != (j.line, j.note) {
        let (_, sum, n) = part.note_sum;
        if n > 3 {
            part.streak = if sum / n as f32 >= 0.5 { part.streak + 1 } else { 0 };
            part.best = part.best.max(part.streak);
        }
        part.note_sum = ((j.line, j.note), 0.0, 0);
    }
    if part.line_sum.0 != j.line {
        let (_, sum, n) = part.line_sum;
        if n > 8 {
            let k = sum / n as f32;
            let grade = [0.9, 0.75, 0.55, 0.3].iter().position(|&b| k >= b).unwrap_or(4) as u8;
            part.rated = Some((at, grade));
        }
        part.line_sum = (j.line, 0.0, 0);
    }
    part.note_sum.1 += j.credit;
    part.note_sum.2 += 1;
    part.line_sum.1 += j.credit;
    part.line_sum.2 += 1;
}

/// Lines of the words alone: each word a note to be heard on, its pitch not counted.
/// Lays the song's lines out again from the melody and words known now: words over the melody, the melody
/// alone, or the words alone scored for rhythm; each singer's scorer begins on them.
fn relay(g: &mut Sing) {
    let lines = match &g.notes {
        Some(t) if !g.words.is_empty() => melody::words_on(&t.notes, &g.words),
        Some(t) => melody::lines(t.notes.clone()),
        None => rhythm_only(&g.words),
    };
    let tuning = g.notes.as_ref().map_or(0.0, |t| t.tuning);
    if lines.is_empty() {
        return;
    }
    for part in &mut g.parts {
        let key = part.scorer.key;
        part.scorer = Scorer::new(lines.clone(), part.scorer.level);
        part.scorer.key = key;
        part.scorer.tuning = tuning;
    }
    g.lines = vec![lines];
}

fn rhythm_only(words: &[Vec<(f64, f64, String)>]) -> Vec<Line> {
    let notes = |w: &Vec<(f64, f64, String)>| {
        w.iter()
            .map(|(from, to, text)| Note {
                start: *from,
                length: to - from,
                pitch: 60,
                kind: Kind::Rap,
                text: format!("{text} "),
            })
            .collect()
    };
    words.iter().map(|w| Line { notes: notes(w) }).collect()
}

/// What to do when the microphone was refused.
const DENIED: &str = "The microphone is not allowed. Allow it for DJ Sugar in Android's settings (Apps, Permissions)";

/// Whether the microphone may be used here, without asking.
fn mic_granted() -> bool {
    #[cfg(target_os = "android")]
    return crate::android::mic_granted();
    #[cfg(not(target_os = "android"))]
    true
}

/// Asks the user for the microphone where the system asks.
fn ask_mic() {
    #[cfg(target_os = "android")]
    crate::android::mic();
}

/// Whether the microphone may be used here; on Android the user is asked.
fn mic_allowed() -> bool {
    #[cfg(target_os = "android")]
    return crate::android::mic();
    #[cfg(not(target_os = "android"))]
    true
}

/// The mix a party left: the voices heard back, the song under them, the effects and each seat's microphone.
mod kept {
    use crate::games::karaoke::Karaoke;

    fn file() -> Option<std::path::PathBuf> {
        crate::store::dir().map(|d| d.join("karaoke-mix.txt"))
    }

    pub fn read(k: &mut Karaoke) {
        let Some(text) = file().and_then(|f| std::fs::read_to_string(f).ok()) else { return };
        take(k, &text);
    }

    pub fn write(k: &Karaoke) {
        if let Some(f) = file() {
            let _ = std::fs::write(f, text(k));
        }
    }

    pub(super) fn text(k: &Karaoke) -> String {
        let seats = k.singers.len().max(k.gains.len());
        let gain = |n: usize| k.singers.get(n).map_or_else(|| k.gains[n], |g| g.gain);
        let gains: Vec<String> = (0..seats).map(|n| gain(n).to_string()).collect();
        let (l, fx) = (k.levels, k.fx);
        format!(
            "hear={}\nmonitor={}\nmusic={}\nvocal={}\nreverb={}\necho={}\ntune={}\ngains={}\n",
            u8::from(k.hear),
            l.monitor,
            l.music,
            l.vocal,
            fx.reverb,
            fx.echo,
            fx.tune,
            gains.join(",")
        )
    }

    pub(super) fn take(k: &mut Karaoke, text: &str) {
        let unit = |v: &str| v.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
        for (key, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "hear" => k.hear = v == "1",
                "monitor" => k.levels.monitor = unit(v).unwrap_or(k.levels.monitor),
                "music" => k.levels.music = unit(v).unwrap_or(k.levels.music),
                "vocal" => k.levels.vocal = unit(v).unwrap_or(k.levels.vocal),
                "reverb" => k.fx.reverb = unit(v).unwrap_or(0.0),
                "echo" => k.fx.echo = unit(v).unwrap_or(0.0),
                "tune" => k.fx.tune = unit(v).unwrap_or(0.0),
                "gains" => k.gains = v.split(',').filter_map(|g| g.parse::<f32>().ok()).collect(),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::Tap as G;
    use crate::state::Target;

    fn karaoke_open() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.games_tap(G::Open(0));
        s
    }

    /// The deck's song of `secs` loaded, its sound kept where the stems come to.
    fn loaded(s: &mut State, secs: usize) -> Arc<djsugar_engine::Audio> {
        s.entries.push(crate::library::file("/nowhere/t.ogg".into(), "t", "a", "m"));
        let mut l = crate::state::tests::song_of(s, s.entries.len() - 1, secs);
        let audio = Arc::new(djsugar_engine::Audio::from_frames(l.rate, vec![[0.0; 2]; l.frames]));
        l.sound = Some(audio.clone());
        (s.decks[0].loaded, s.decks[0].loading) = (Some(l), false);
        audio
    }

    /// The song's voice taken out: its stems all made.
    fn voice_out_of(audio: &djsugar_engine::Audio) {
        use djsugar_engine::stems::{MAX_STEMS, Stems, default_info};
        let frames = vec![[[0.0; 2]; MAX_STEMS]; audio.len()];
        assert!(audio.set_stems(Stems::from_frames(default_info(), audio.sample_rate, &frames)));
    }

    /// A song file sung on the games page, nothing loaded yet.
    fn sung() -> State {
        let mut s = karaoke_open();
        s.view = crate::state::View::Games;
        let song = djsugar_engine::karaoke::songtxt::parse("#BPM:120\n: 40 8 0 la\n: 48 8 2 la\nE").expect("reads");
        s.games.karaoke.files = vec![Arc::new(karaoke::SongFile { audio: "/nowhere/t.ogg".into(), song })];
        s.games_tap(G::Karaoke(Tap::SingFile(0)));
        s
    }

    fn played(s: &State) -> bool {
        s.play_asked[DECK].is_some_and(|p| p.0)
    }

    fn secs(n: f64) {
        crate::clock::pass(std::time::Duration::from_secs_f64(n));
    }

    /// The engine's levels read back as the deck's mixer shows them.
    fn read_back(s: &mut State, stems: [f64; 4], volume: f64) {
        let mut m = s.seen_mixer;
        m.decks[DECK].stem_levels = stems;
        m.decks[DECK].volume = volume;
        s.follow_mixer(m);
    }

    #[test]
    fn karaokes_muted_voice_is_never_the_decks_own_and_the_users_stems_come_back() {
        let mut s = karaoke_open();
        s.view = crate::state::View::Games;
        // The user's own: drums out, the voice at half.
        s.decks[DECK].stem_levels = [0.0, 1.0, 1.0, 0.5];
        s.decks[DECK].volume = 0.9;
        read_back(&mut s, [0.0, 1.0, 1.0, 0.5], 0.81);
        let song = djsugar_engine::karaoke::songtxt::parse("#BPM:120\n: 40 8 0 la\n: 48 8 2 la\nE").expect("reads");
        s.games.karaoke.files = vec![Arc::new(karaoke::SongFile { audio: "/nowhere/t.ogg".into(), song })];
        s.games_tap(G::Karaoke(Tap::SingFile(0)));
        voice_out_of(&loaded(&mut s, 10));
        s.games_tick();
        assert!(s.games.karaoke.sing.is_some(), "singing");
        // The engine has the voice out and the music at karaoke's level; read back, it is not the user's.
        read_back(&mut s, [0.0, 1.0, 1.0, 0.0], 0.25);
        assert_eq!(s.decks[DECK].stem_levels, [0.0, 1.0, 1.0, 0.5], "karaoke's mute stays karaoke's");
        assert!((s.decks[DECK].volume - 0.9).abs() < 1e-6, "and so does its music level");
        // What is saved while singing (the app closed mid song) is these own levels: no karaoke mute.
        s.games_tap(G::Karaoke(Tap::Cancel));
        assert!(s.games.karaoke.sing.is_none(), "left");
        assert_eq!(s.decks[DECK].stem_levels, [0.0, 1.0, 1.0, 0.5], "the user's own mutes kept, the voice back");
    }

    #[test]
    fn nothing_plays_until_the_voice_is_out_then_three_two_one_on_the_beat() {
        let mut s = sung();
        let audio = loaded(&mut s, 10);
        for _ in 0..50 {
            s.games_tick();
            secs(1.0);
        }
        let g = s.games.karaoke.sing.as_ref().expect("waiting");
        assert!(!played(&s) && !g.started, "the song with its voice in is never heard");
        assert!(matches!(g.lead, Lead::Getting { split, .. } if split == 0.0), "{:?}", g.lead);
        voice_out_of(&audio);
        s.games_tick();
        let Some(Lead::Counting { beat, start, .. }) = s.games.karaoke.sing.as_ref().map(|g| g.lead.clone()) else {
            panic!("counted in once the voice is out");
        };
        assert_eq!((beat, start), (1.0, 0.0), "each second with no tempo, from the top for a short intro");
        assert!(s.pace().touch, "every refresh while the numbers move");
        secs(2.9);
        s.games_tick();
        assert!(!played(&s), "the mic is open but the song waits for the count");
        secs(0.2);
        s.games_tick();
        assert!(played(&s) && s.games.karaoke.sing.as_ref().is_some_and(|g| g.started));
        assert!(!s.karaoke_counting(), "the count's pace ends with it");
    }

    #[test]
    fn the_count_shows_three_two_one_each_on_its_beat() {
        let shown: Vec<Option<u8>> =
            [0.0, 0.49, 0.5, 0.99, 1.0, 1.49, 1.5].iter().map(|&t| karaoke::count_at(t, 0.5).map(|c| c.0)).collect();
        assert_eq!(shown, [Some(3), Some(3), Some(2), Some(2), Some(1), Some(1), None]);
        assert!((karaoke::count_at(0.25, 0.5).expect("three").1 - 0.5).abs() < 1e-6, "half way through its beat");
        assert_eq!(count_beat(0.5), 1.0, "120 BPM counts every other beat");
        assert!((count_beat(60.0 / 90.0) - 60.0 / 90.0).abs() < 1e-9, "90 BPM on each beat");
    }

    #[test]
    fn a_long_intro_is_begun_a_little_before_the_first_line() {
        let mut s = karaoke_open();
        let song = djsugar_engine::karaoke::songtxt::parse("#BPM:60\n#GAP:15000\n: 0 4 0 la\nE").expect("reads");
        s.games.karaoke.files = vec![Arc::new(karaoke::SongFile { audio: "/nowhere/t.ogg".into(), song })];
        s.games_tap(G::Karaoke(Tap::SingFile(0)));
        voice_out_of(&loaded(&mut s, 20));
        s.games_tick();
        let g = s.games.karaoke.sing.as_ref().expect("counting");
        let Lead::Counting { start, .. } = g.lead else { panic!("{:?}", g.lead) };
        assert!((start - (first_sung(g).expect("a line") - LEAD_IN)).abs() < 1e-9 && start > 10.0, "{start}");
    }

    #[test]
    fn leaving_while_it_gets_ready_plays_and_scores_nothing() {
        let mut s = sung();
        loaded(&mut s, 10);
        s.games_tick();
        s.games_tap(G::Karaoke(Tap::Cancel));
        s.games_tick();
        let k = &s.games.karaoke;
        assert!(k.sing.is_none() && k.results.is_empty() && !played(&s), "back to the songs, silent");
        // The stage's own way back does the same before the song plays.
        let mut s = sung();
        voice_out_of(&loaded(&mut s, 10));
        s.games_tick();
        s.games_tap(G::Karaoke(Tap::Stop));
        let k = &s.games.karaoke;
        assert!(k.sing.is_none() && k.results.is_empty() && !played(&s), "left in the count, nothing scored");
    }

    #[test]
    fn a_voice_that_will_not_come_out_is_told_and_the_singers_choose() {
        let mut s = sung();
        loaded(&mut s, 10);
        s.games_tick();
        secs(STEMS_WAIT + 1.0);
        s.games_tick();
        let g = s.games.karaoke.sing.as_ref().expect("still there");
        assert!(matches!(&g.lead, Lead::Stuck(why) if why.contains("after a minute")), "{:?}", g.lead);
        secs(30.0);
        s.games_tick();
        assert!(!played(&s), "no song with its voice in unless chosen");
        s.games_tap(G::Karaoke(Tap::Original));
        assert!(s.games.karaoke.sing.as_ref().is_some_and(|g| matches!(g.lead, Lead::Counting { .. })));
        secs(3.1);
        s.games_tick();
        assert!(played(&s), "sung with the original voice, as chosen");
        // Or back, the other choice.
        let mut s = sung();
        loaded(&mut s, 10);
        s.games_tick();
        secs(STEMS_WAIT + 1.0);
        s.games_tick();
        s.games_tap(G::Karaoke(Tap::Cancel));
        assert!(s.games.karaoke.sing.is_none() && !played(&s));
    }

    #[test]
    fn opening_karaoke_seats_a_singer_and_taps_manage_the_party() {
        let mut s = karaoke_open();
        assert_eq!(s.games.karaoke.singers.len(), 1);
        s.games_tap(G::Karaoke(Tap::AddSinger));
        s.games_tap(G::Karaoke(Tap::AddSinger));
        assert_eq!(s.games.karaoke.singers[2].name, "Singer 3");
        s.karaoke_named(1, "Nino");
        assert_eq!(s.games.karaoke.singers[1].name, "Nino");
        s.games_tap(G::Karaoke(Tap::Key(1)));
        s.games_tap(G::Karaoke(Tap::SetTempo(-9)));
        assert_eq!((s.games.karaoke.key, s.games.karaoke.tempo), (1, -TEMPO_STEPS));
        s.games_tap(G::Karaoke(Tap::Level(2)));
        assert_eq!(s.games.karaoke.level, Level::Hard);
        s.games_tap(G::Karaoke(Tap::QueuePlaying));
        assert!(s.games.karaoke.queue.is_empty(), "nothing on a deck to queue");
        assert!(s.games.karaoke.note.is_some());
        s.games_tap(G::Karaoke(Tap::RemoveSinger(0)));
        assert_eq!(s.games.karaoke.singers[0].name, "Nino");
        let _ = Target::Games(G::Back);
    }

    #[test]
    fn a_song_file_in_the_queue_is_sung_and_scored() {
        let mut s = karaoke_open();
        let song = djsugar_engine::karaoke::songtxt::parse("#TITLE:Tune\n#ARTIST:Band\n#BPM:120\n: 0 4 0 la\nE")
            .expect("reads");
        let f = Arc::new(karaoke::SongFile { audio: "/nowhere/t.ogg".into(), song });
        s.games.karaoke.files = vec![f];
        s.games_tap(G::Karaoke(Tap::QueueFile(0)));
        assert_eq!(s.games.karaoke.queue[0].song.title(), "Band - Tune");
        s.games_tap(G::Karaoke(Tap::Sing(0)));
        let g = s.games.karaoke.sing.as_ref().expect("singing");
        assert_eq!(g.parts.len(), 1);
        assert_eq!(g.lines[0][0].notes[0].pitch, 60);
        voice_out_of(&loaded(&mut s, 10));
        s.games_tick();
        secs(4.0);
        s.games_tick();
        s.games_tap(G::Karaoke(Tap::Stop));
        assert!(s.games.karaoke.sing.is_none());
        assert_eq!(s.games.karaoke.results.len(), 1);
        assert_eq!(s.games.karaoke.results[0].totals.points, 0.0);
    }

    #[test]
    fn the_backing_follows_the_deck_steadily_under_the_take() {
        let frames: Vec<[f32; 2]> = (0..48_000).map(|i| [i as f32, -(i as f32)]).collect();
        let audio = djsugar_engine::Audio::from_frames(48_000, frames);
        // The deck at 0.5 s as the first batch came in, wobbling a little, then at double speed.
        let marks = [(4_800, 0.6, 1.0), (9_600, 0.701, 1.0), (14_400, 0.799, 1.0), (19_200, 1.0, 2.0)];
        let b = backing(&audio, &marks, 24_000, 48_000, 0.0, 0.0);
        assert_eq!(b.len(), 24_000);
        assert!((b[0][0] - 24_000.0).abs() < 60.0, "starts where the deck stood: {}", b[0][0]);
        assert!((b[1][0] - b[0][0] - 1.0).abs() < 1e-3, "one source frame a sample at speed one");
        assert_eq!(b[23_999], [0.0; 2], "silent past the song's end");
        let late = backing(&audio, &marks[..1], 4_800, 48_000, 0.1, 0.0);
        assert!((late[0][0] - 19_200.0).abs() < 1.0, "read earlier by the delay");
    }

    #[test]
    fn a_duet_gives_the_second_singer_the_second_part() {
        let song = djsugar_engine::karaoke::songtxt::parse("#BPM:100\nP1\n: 0 2 0 a\nP2\n: 4 2 3 b\nE").expect("reads");
        let f = Song::File(Arc::new(karaoke::SongFile { audio: "d.ogg".into(), song }));
        assert_eq!(Karaoke::parts_of(&f, 3), vec![0, 1, 0]);
    }

    #[test]
    fn a_voice_with_no_melody_yet_is_read_out_and_heard() {
        let mut s = karaoke_open();
        let song = djsugar_engine::karaoke::songtxt::parse("#TITLE:Tune\n#BPM:120\n: 80 4 0 la\nE").expect("reads");
        let f = Arc::new(karaoke::SongFile { audio: "/nowhere/t.ogg".into(), song });
        s.games.karaoke.files = vec![f];
        s.games_tap(G::Karaoke(Tap::QueueFile(0)));
        s.games_tap(G::Karaoke(Tap::Sing(0)));
        let fx = s.games.karaoke.fx;
        let part = &mut s.games.karaoke.sing.as_mut().expect("singing").parts[0];
        let rate = part.rate as f32;
        let knobs = Knobs { at: 0.0, speed: 1.0, gain: 1.0, fx, monitor: 1.0, started: true };
        let mut ear = Ear::new(part.name.clone(), part.rate, None, knobs);
        // A sung A3 (220 Hz) as the microphone would give it, a tenth of a second at a time, before any note.
        for b in 0..10 {
            let mut raw: Vec<f32> = (0..part.rate as usize / 10)
                .map(|i| 0.3 * (std::f32::consts::TAU * 220.0 * (b as f32 * rate / 10.0 + i as f32) / rate).sin())
                .collect();
            ear.knobs.at = 0.1 * f64::from(b + 1);
            let mut frames = Vec::new();
            ear.hear(&mut raw, &mut frames);
            scored(part, &frames, ear.knobs.at, 0.0);
        }
        assert_eq!(part.heard, (true, true), "the mic's sound and its first note are told at once");
        assert_eq!(ear.heard, (true, true));
        assert!(part.level > 0.01, "the meter moves: {}", part.level);
        let m = part.trail.back().expect("the voice is drawn without a melody").1;
        assert!((m - 57.0).abs() < 0.5, "read out as A3: {m}");
        assert_eq!(ear.take.len(), part.rate as usize, "the take keeps every sample");
    }

    #[test]
    fn the_screen_s_tick_reads_the_voice_but_never_works_it() {
        let mut s = karaoke_open();
        let song = djsugar_engine::karaoke::songtxt::parse("#BPM:120\n: 0 400 0 la\nE").expect("reads");
        s.games.karaoke.files = vec![Arc::new(karaoke::SongFile { audio: "/nowhere/t.ogg".into(), song })];
        s.games_tap(G::Karaoke(Tap::QueueFile(0)));
        s.games_tap(G::Karaoke(Tap::Sing(0)));
        voice_out_of(&loaded(&mut s, 20));
        s.games_tick();
        crate::clock::pass(std::time::Duration::from_secs(4));
        s.games_tick();
        assert!(s.games.karaoke.sing.as_ref().is_some_and(|g| g.started), "counted in");
        let (voice, mut mic) = Voice::fed("test".into(), 48_000);
        let g = s.games.karaoke.sing.as_mut().expect("singing");
        let knobs = Knobs { at: 0.0, speed: 1.0, gain: 1.0, fx: s.games.karaoke.fx, monitor: 0.0, started: false };
        g.parts[0].line = Some(ear::Line::spawn(Ear::new("test".into(), 48_000, None, knobs), voice));
        let before = ear::WORKED.with(std::cell::Cell::get);
        for i in 0..400 {
            for j in 0..480 {
                let _ = mic.push(0.3 * (std::f32::consts::TAU * 220.0 * (i * 480 + j) as f32 / 48_000.0).sin());
            }
            s.games_tick();
            std::thread::sleep(std::time::Duration::from_millis(2));
            if s.games.karaoke.sing.as_ref().is_some_and(|g| !g.parts[0].trail.is_empty()) {
                break;
            }
        }
        let part = &s.games.karaoke.sing.as_ref().expect("singing").parts[0];
        assert!(part.heard == (true, true) && part.level > 0.01, "the ear's frames reach the screen: {}", part.level);
        assert_eq!(ear::WORKED.with(std::cell::Cell::get), before, "no voice is worked on the screen's thread");
    }

    #[test]
    fn each_mic_s_gain_goes_into_the_take_and_the_monitor_its_own_level() {
        let mut s = karaoke_open();
        s.games_tap(G::Karaoke(Tap::AddSinger));
        let song = djsugar_engine::karaoke::songtxt::parse("#BPM:100\nP1\n: 0 2 0 a\nP2\n: 4 2 3 b\nE").expect("reads");
        s.games.karaoke.files = vec![Arc::new(karaoke::SongFile { audio: "/nowhere/d.ogg".into(), song })];
        s.games_tap(G::Karaoke(Tap::QueueFile(0)));
        s.games_tap(G::Karaoke(Tap::Sing(0)));
        s.games_tap(G::Karaoke(Tap::SetFx(Slider::Gain(1), 5)));
        s.games_tap(G::Karaoke(Tap::SetFx(Slider::Monitor, 10)));
        s.games_tap(G::Karaoke(Tap::SetFx(Slider::Music, 15)));
        s.games_tap(G::Karaoke(Tap::SetFx(Slider::Vocal, 6)));
        let k = &s.games.karaoke;
        assert!(k.guide && (k.levels.vocal - 0.3).abs() < 1e-6, "the guide voice follows its slider");
        assert!((guide_level(k) - 0.3).abs() < 1e-6);
        assert_eq!((k.singers[0].gain, k.singers[1].gain), (1.0, 0.5));
        assert_eq!((k.levels.monitor, k.levels.music, Slider::Gain(1).told(k)), (0.5, 0.75, "50%".to_string()));
        let (fx, monitor) = (k.fx, k.levels.monitor);
        let part = &mut s.games.karaoke.sing.as_mut().expect("singing").parts[1];
        assert_eq!(part.gain, 0.5, "the song sung follows the slider");
        let knobs = Knobs { at: 0.01, speed: 1.0, gain: part.gain, fx, monitor, started: true };
        let mut ear = Ear::new(part.name.clone(), part.rate, Some(Monitor::open(1, part.rate, 48_000)), knobs);
        let mut raw = vec![0.4; 480];
        ear.hear(&mut raw, &mut Vec::new());
        assert!(ear.take.iter().all(|v| (v - 0.2).abs() < 1e-6), "the take at half: {}", ear.take[0]);
        assert!(raw.iter().all(|v| (v - 0.05).abs() < 1e-6), "heard back at a quarter of it: {}", raw[0]);
        // The mixer opens over the stage in one touch and shuts with the next.
        s.games_tap(G::Karaoke(Tap::Mixer));
        assert!(s.games.karaoke.panel && s.games.karaoke.pane == karaoke::Pane::Mix);
        s.games_tap(G::Karaoke(Tap::Mixer));
        assert!(!s.games.karaoke.panel);
        let mut again = Karaoke::default();
        kept::take(&mut again, &kept::text(&s.games.karaoke));
        again.seat("A".into(), Input::Mic(String::new()));
        again.seat("B".into(), Input::Mic(String::new()));
        assert_eq!((again.singers[1].gain, again.levels), (0.5, s.games.karaoke.levels), "kept for the next party");
    }

    #[test]
    fn a_tune_read_from_the_stem_goes_under_the_words_with_its_tuning() {
        let mut s = sung();
        let (tx, rx) = channel();
        let g = s.games.karaoke.sing.as_mut().expect("singing");
        (g.from_file, g.melody, g.words) = (false, Some(rx), vec![vec![(1.0, 1.5, "la".into())]]);
        let note = Note { start: 0.9, length: 0.8, pitch: 62, ..Note::default() };
        tx.send(Ok(melody::Tune { notes: vec![note], tuning: 0.3 })).expect("sent");
        s.karaoke_words_tick();
        let g = s.games.karaoke.sing.as_ref().expect("singing");
        assert!(g.melody.is_none() && g.status.is_empty());
        let n = &g.lines[0][0].notes[0];
        assert_eq!((n.pitch, n.start, n.text.as_str()), (62, 1.0, "la "));
        assert!(g.parts.iter().all(|p| p.scorer.tuning == 0.3));
    }

    #[test]
    fn words_without_a_melody_are_scored_for_rhythm() {
        let lines = rhythm_only(&[vec![(1.0, 1.4, "hey".into())]]);
        assert_eq!(lines[0].notes[0].kind, Kind::Rap);
        let mut sc = Scorer::new(lines, Level::Hard);
        for i in 0..40 {
            sc.frame(1.0 + f64::from(i) * 0.01, Some(50.0));
        }
        assert_eq!(sc.totals().points, djsugar_engine::karaoke::score::MOST);
    }
}
