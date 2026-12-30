//! Karaoke in the Games tab: singers with their microphones or phones, a queue of songs, then the song sung
//! with its voice taken out, the melody's notes and each singer's pitch line over the words, and the scores.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::sync::mpsc::Receiver;

pub mod ear;
mod home;
mod lead;
pub(crate) mod look;
mod party;
mod results;
mod stage;

use djsugar_engine::karaoke::fx::Amounts;
use djsugar_engine::karaoke::lan;
use djsugar_engine::karaoke::melody::{Line, Tune};
use djsugar_engine::karaoke::pitch::Live;
use djsugar_engine::karaoke::score::{Level, Scorer, Totals};
use djsugar_engine::karaoke::songtxt;
use djsugar_engine::karaoke::voice::Voice;
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use crate::library::Entry;
use crate::state::State;

/// The singers' colours, in seat order.
pub const COLOURS: [u32; 6] =
    [rgb(0x2fd8ee), rgb(0xff3d7f), rgb(0x34d399), rgb(0xfbbf24), rgb(0x8b5cf6), rgb(0xff8a3d)];
/// Seconds of pitch line kept behind the singing.
pub const TRAIL: f64 = 6.0;

/// What a tap on the karaoke pages does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    AddSinger,
    Rename(u8),
    /// Steps a singer's microphone on to the next one there is.
    Input(u8),
    RemoveSinger(u8),
    Level(u8),
    Key(i8),
    /// The key and tempo set at once by a place on their sliders.
    SetKey(i8),
    SetTempo(i8),
    /// The singers' delay set by a place on its slider (steps of 20 ms), or nudged by 10 ms.
    SetDelay(u8),
    Delay(i8),
    /// An effect on the voices set to a twentieth of the way along its slider.
    SetFx(Slider, u8),
    /// The singers hear themselves in the mix.
    Hear,
    /// A slider pressed or dragged: its value follows the finger.
    Slide(Slider),
    /// The song's own voice kept faintly to sing along to, or taken out whole.
    Guide,
    /// Takes saved as the voice alone, or over the song.
    VoiceOnly,
    /// Takes kept at all.
    Rec,
    Calibrate,
    /// Phones on this network may join as microphones.
    Room,
    /// This device is a microphone for a room on the network.
    BeMic,
    QueuePlaying,
    QueueFile(u16),
    /// A song of the library, by its place among the entries.
    QueueEntry(u32),
    /// Sung now: put first in the queue and begun.
    SingFile(u16),
    SingEntry(u32),
    /// The home page, dragged and flung.
    Scroll,
    Unqueue(u8),
    Sing(u8),
    /// The party page open or shut.
    Party(bool),
    /// The settings pane: which of its parts, and open or shut where it lies over the stage.
    Pane(u8),
    Panel,
    /// The voices' and the song's levels, opened from the stage in one touch.
    Mixer,
    Restart,
    Pause,
    Stop,
    Done,
    /// The last song once more, with the same singers.
    Again,
    /// The microphone check open or shut.
    MicCheck,
    /// A song found on the streaming services, by its place among the search's songs: fetched, then sung.
    SingHit(u16),
    /// Leaves a song still getting ready or counting in, nothing scored.
    Cancel,
    /// Sings a song whose voice would not come out with its own voice in.
    Original,
}

/// The sliders of the settings pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slider {
    Key,
    Tempo,
    Delay,
    Reverb,
    Echo,
    Tune,
    /// A singer's microphone, by their seat in the party.
    Gain(u8),
    /// The voices heard back in the speakers.
    Monitor,
    /// The song under the voices.
    Music,
    /// How much of the song's own singer is left in when kept as a guide.
    Vocal,
}

impl Tap {
    /// Taps on what the home page scrolls: they act as the finger lifts without having moved.
    pub fn on_lift(self) -> bool {
        matches!(
            self,
            Tap::SingFile(_)
                | Tap::SingEntry(_)
                | Tap::SingHit(_)
                | Tap::QueueFile(_)
                | Tap::QueueEntry(_)
                | Tap::Scroll
        )
    }
}

impl Slider {
    /// How many places it stops at.
    pub fn steps(self) -> usize {
        match self {
            Slider::Key => 25,
            Slider::Tempo => (TEMPO_STEPS * 2 + 1) as usize,
            Slider::Delay => 41,
            Slider::Reverb | Slider::Echo | Slider::Tune | Slider::Monitor | Slider::Music | Slider::Vocal => 21,
            Slider::Gain(_) => GAIN_STEPS + 1,
        }
    }

    /// The place it is at now.
    pub fn now(self, k: &Karaoke) -> usize {
        match self {
            Slider::Key => (i32::from(k.key) + 12) as usize,
            Slider::Tempo => (k.tempo + TEMPO_STEPS) as usize,
            Slider::Delay => ((k.delay * 1000.0 / 20.0).round() as usize).min(40),
            Slider::Reverb => (k.fx.reverb * 20.0).round() as usize,
            Slider::Echo => (k.fx.echo * 20.0).round() as usize,
            Slider::Tune => (k.fx.tune * 20.0).round() as usize,
            Slider::Gain(i) => {
                let g = k.singers.get(usize::from(i)).map_or(1.0, |g| g.gain);
                ((g * GAIN_STEPS as f32 / MOST_GAIN).round() as usize).min(GAIN_STEPS)
            }
            Slider::Monitor => (k.levels.monitor * 20.0).round() as usize,
            Slider::Music => (k.levels.music * 20.0).round() as usize,
            Slider::Vocal => (k.levels.vocal * 20.0).round() as usize,
        }
    }

    /// The tap that sets place `i`.
    pub fn set(self, i: usize) -> Tap {
        let i = i.min(self.steps() - 1);
        match self {
            Slider::Key => Tap::SetKey(i as i8 - 12),
            Slider::Tempo => Tap::SetTempo(i as i8 - TEMPO_STEPS),
            Slider::Delay => Tap::SetDelay(i as u8),
            _ => Tap::SetFx(self, i as u8),
        }
    }

    /// What it is set to, in words.
    pub fn told(self, k: &Karaoke) -> String {
        let n = self.now(k);
        match self {
            Slider::Gain(_) => format!("{}%", n * 10),
            _ if n == 0 => "Off".into(),
            _ => format!("{}%", n * 5),
        }
    }
}

/// How loud the song's own voice stays at first when kept as a guide.
pub const GUIDE: f32 = 0.2;

/// A microphone's gain runs from silent to twice as loud, in tenths.
pub const MOST_GAIN: f32 = 2.0;
pub const GAIN_STEPS: usize = 20;

/// How loud the voices are heard back and the song is under them, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub monitor: f32,
    pub music: f32,
    /// The song's own voice while the guide is on, 0 to 1.
    pub vocal: f32,
}

impl Default for Levels {
    fn default() -> Self {
        Self { monitor: 0.8, music: 1.0, vocal: GUIDE }
    }
}

/// Where a singer's voice comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// An input device by name; empty for the system's default.
    Mic(String),
    /// A phone that joined the room, by the name it gave.
    Phone(String),
}

#[derive(Clone, Debug)]
pub struct Singer {
    pub name: String,
    pub input: Input,
    /// How much the microphone is turned up: 1 as it comes.
    pub gain: f32,
}

/// A song in the queue: from the library, sung against the melody in its vocal stem, or from a song file.
#[derive(Clone, Debug)]
pub enum Song {
    Entry(Entry),
    File(Arc<SongFile>),
}

#[derive(Debug)]
pub struct SongFile {
    pub audio: PathBuf,
    pub song: songtxt::Song,
}

impl Song {
    /// The song's audio file, where its cover is looked for.
    pub fn path(&self) -> Option<std::path::PathBuf> {
        match self {
            Song::Entry(e) => match &e.source {
                crate::library::Source::File(p) => Some(p.to_path_buf()),
                crate::library::Source::Sample(_) => None,
            },
            Song::File(f) => Some(f.audio.clone()),
        }
    }

    /// The song's name and who it is by.
    pub fn names(&self) -> (String, String) {
        match self {
            Song::Entry(e) => (e.title.to_string(), e.artist.to_string()),
            Song::File(f) => (f.song.title.clone(), f.song.artist.clone()),
        }
    }

    pub fn duet(&self) -> bool {
        matches!(self, Song::File(f) if f.song.parts.len() > 1)
    }

    pub fn title(&self) -> String {
        match self {
            Song::Entry(e) if e.artist.is_empty() => e.title.to_string(),
            Song::Entry(e) => format!("{} - {}", e.artist, e.title),
            Song::File(f) if f.song.artist.is_empty() => f.song.title.clone(),
            Song::File(f) => format!("{} - {}", f.song.artist, f.song.title),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub song: Song,
    pub singers: Vec<usize>,
}

/// One singer's side of a song being sung.
pub struct Part {
    pub name: String,
    /// The singer's seat in the party, and their microphone's gain.
    pub singer: usize,
    pub gain: f32,
    pub colour: u32,
    /// The song file's part sung (0, or 1 for the second singer of a duet).
    pub part: usize,
    pub scorer: Scorer,
    /// The microphone heard off the screen's thread, at `rate` (none when it would not open).
    pub line: Option<ear::Line>,
    pub rate: u32,
    /// Recent frames: song seconds, pitch drawn and how well it was sung.
    pub trail: VecDeque<(f64, f32, f32)>,
    pub level: f32,
    /// Notes sung well in a row, and the most in a row.
    pub streak: u32,
    pub best: u32,
    /// The note and line being judged, with the credit summed and frames counted over each.
    pub note_sum: ((usize, usize), f32, u32),
    pub line_sum: (usize, f32, u32),
    /// The last line's rating (0 best to 4) and the song's seconds it was given at.
    pub rated: Option<(f64, u8)>,
    /// Whether the voice's first sound and first pitch have come yet, each told in the log once.
    pub heard: (bool, bool),
}

/// The microphone check: the first singer's mic opened alone, how loud it is and the note it hears.
pub struct MicCheck {
    pub voice: Option<Voice>,
    pub live: Live,
    pub level: f32,
    /// The note heard last (MIDI), kept a moment after the voice stops.
    pub pitch: Option<(f32, u64)>,
    pub samples: u64,
    pub error: Option<String>,
    /// When the microphone was asked for or opened, to tell a refusal or a silent input after a while.
    pub since: std::time::Instant,
    pub asking: bool,
    pub raw: Vec<f32>,
}

impl MicCheck {
    pub fn new() -> Self {
        let since = crate::clock::now();
        Self {
            voice: None,
            live: Live::new(48_000),
            level: 0.0,
            pitch: None,
            samples: 0,
            error: None,
            since,
            asking: false,
            raw: Vec::new(),
        }
    }
}

/// A song being sung.
pub struct Sing {
    pub deck: usize,
    pub title: String,
    pub artist: String,
    pub paused: bool,
    /// The middle pitch of each lane's view, eased toward the notes near now.
    pub mids: [f32; 2],
    pub parts: Vec<Part>,
    /// Each part's lines, as drawn.
    pub lines: Vec<Vec<Line>>,
    /// The melody being worked out from the vocal stem and its percent done, with the words to lay over it.
    pub melody: Option<Receiver<Result<Tune, String>>>,
    pub reading: Arc<AtomicU8>,
    pub words: Vec<Vec<(f64, f64, String)>>,
    /// The melody once found, kept to lay lyrics coming later over it.
    pub notes: Option<Tune>,
    /// The deck's lyrics as last laid out (see [`lyric_mark`]), and how they stand now.
    pub lyric_mark: (usize, usize, u64),
    pub words_are: Words,
    /// When the song began, to give up looking for its words a while after.
    pub looked: Option<std::time::Instant>,
    pub status: String,
    pub started: bool,
    /// Where the song stands before it plays, and whether the notes came from a song file.
    pub lead: Lead,
    pub from_file: bool,
    /// The song's seconds as last seen, and when the deck was last heard playing.
    pub at: f64,
    pub idle: u32,
}

/// A song before it plays: nothing is heard until its voice is out and it is counted in.
#[derive(Clone, Debug, PartialEq)]
pub enum Lead {
    /// Getting ready: when the voice was asked out, how much of it is out (0 to 1), and since when it all is.
    Getting { asked: Option<std::time::Instant>, split: f32, out: Option<std::time::Instant> },
    /// The voice would not come out, and why: sung with it in, or left.
    Stuck(String),
    /// Counted in from `from`, a number every `beat` seconds, then played from `start` seconds.
    Counting { from: std::time::Instant, beat: f64, start: f64 },
}

/// Numbers counted in before a song plays.
pub const COUNT: u8 = 3;

/// The number shown `secs` into a count in of `beat` seconds a number, and how far through its beat (0 to 1);
/// None once the count is over.
pub fn count_at(secs: f64, beat: f64) -> Option<(u8, f32)> {
    let k = secs.max(0.0) / beat.max(0.01);
    (k < f64::from(COUNT)).then(|| (COUNT - k as u8, k.fract() as f32))
}

/// How the words of a song sung stand, told on the stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Words {
    /// Being looked for (online, then timed to the voice).
    #[default]
    Finding,
    /// Plain lyrics spread over the song while they are timed to its voice.
    Timing,
    Timed,
    /// None found anywhere.
    None,
}

/// A singer's results.
#[derive(Clone, Debug)]
pub struct Score {
    pub name: String,
    pub colour: u32,
    pub totals: Totals,
    pub saved: Option<PathBuf>,
}

#[derive(Default)]
pub struct Karaoke {
    pub singers: Vec<Singer>,
    pub queue: Vec<Turn>,
    pub files: Vec<Arc<SongFile>>,
    pub files_scanned: bool,
    pub scan: Option<Receiver<Vec<Arc<SongFile>>>>,
    pub scroll: crate::listen::motion::Scroll,
    /// When the home page last moved on, for its glide.
    pub stepped: Option<std::time::Instant>,
    pub level: Level,
    pub key: i8,
    /// Tempo in percent steps either way.
    pub tempo: i8,
    pub guide: bool,
    /// Takes saved as the voice alone, not over the song.
    pub voice_only: bool,
    /// The singers' delay in seconds, sound out to voice in.
    pub delay: f64,
    pub calibrating: Option<(std::time::Instant, Option<Option<String>>)>,
    pub room: Option<lan::Room>,
    pub phones: Vec<Voice>,
    pub mic: Option<lan::Mic>,
    pub mic_finding: Option<Receiver<Result<lan::Mic, String>>>,
    pub microphones: Vec<String>,
    pub listing: Option<Receiver<Vec<String>>>,
    pub sing: Option<Sing>,
    pub results: Vec<Score>,
    pub note: Option<String>,
    pub page: Page,
    pub pane: Pane,
    /// The settings pane shown over the stage where there is no room beside it.
    pub panel: bool,
    /// Takes not kept.
    pub no_takes: bool,
    /// The effects on the voices, heard back when `hear` is on and kept in the takes.
    pub fx: Amounts,
    pub hear: bool,
    pub levels: Levels,
    /// The mix settings read back from the last party, once, and each seat's microphone gain kept there.
    pub kept_read: bool,
    pub gains: Vec<f32>,
    /// Songs sung lately, newest first, and the last turn to sing again.
    pub recent: Vec<Song>,
    pub last: Option<Turn>,
    /// Frames drawn since the tab opened, and the frame the scores came up.
    pub frame: u64,
    pub results_at: u64,
    /// The sung song's cover blurred for the stage's ground, by the cover's key.
    pub haze: Option<(u64, crate::state::Art)>,
    pub check: Option<MicCheck>,
    /// A song waiting for the microphone to be allowed: its place in the queue and when it was asked.
    pub mic_wait: Option<(usize, std::time::Instant)>,
    /// The words last asked of every streaming service, and the words typed with the frame they last changed.
    pub asked: String,
    pub typed: (String, u64),
    /// A streamed song being fetched to sing: its ID, name and the deck's load count when it was asked.
    pub fetch: Option<(String, String, u64)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Party,
}

/// The parts of the settings pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Sing,
    Mics,
    Mix,
    Song,
}

impl Pane {
    pub const ALL: [Pane; 4] = [Pane::Sing, Pane::Mics, Pane::Mix, Pane::Song];
    pub fn name(self) -> &'static str {
        match self {
            Pane::Sing => "Sing",
            Pane::Mics => "Mics",
            Pane::Mix => "Mix",
            Pane::Song => "Song",
        }
    }
}

/// The tempo moves by this share a step, and goes this many steps either way.
pub const TEMPO_STEP: f64 = 0.02;
pub const TEMPO_STEPS: i8 = 4;

impl Karaoke {
    /// A singer seated next, with the gain their seat had last time.
    pub fn seat(&mut self, name: String, input: Input) {
        let gain = self.gains.get(self.singers.len()).copied().filter(|g| g.is_finite()).unwrap_or(1.0);
        self.singers.push(Singer { name, input, gain: gain.clamp(0.0, MOST_GAIN) });
    }

    /// A singer's name for the next seat.
    pub fn next_name(&self) -> String {
        format!("Singer {}", self.singers.len() + 1)
    }

    /// The inputs a singer can step through: the default mic, each device, then each phone joined.
    pub fn inputs(&self) -> Vec<Input> {
        let mut all = vec![Input::Mic(String::new())];
        all.extend(self.microphones.iter().cloned().map(Input::Mic));
        all.extend(self.phones.iter().map(|v| Input::Phone(v.name.clone())));
        all
    }

    /// Who sings each part of `song`: a duet's parts go to the first two singers in turn.
    pub fn parts_of(song: &Song, singers: usize) -> Vec<usize> {
        let parts = match song {
            Song::File(f) => f.song.parts.len(),
            Song::Entry(_) => 1,
        };
        (0..singers).map(|i| if parts > 1 { i % parts } else { 0 }).collect()
    }
}

pub fn input_label(i: &Input) -> String {
    match i {
        Input::Mic(d) if d.is_empty() => "Microphone".into(),
        Input::Mic(d) => d.clone(),
        Input::Phone(p) => format!("Phone: {p}"),
    }
}

/// Word times from lyrics: timed words as they are; a line timed alone has its words spread over it; plain
/// lyrics (no times at all) are spread over the middle of a song `secs` long until they are timed.
pub fn words_of(lines: &[djsugar_engine::lyrics::Line], secs: f64) -> Vec<Vec<(f64, f64, String)>> {
    let plain = lines.iter().all(|l| l.start.is_none());
    let (from, step) = (secs * 0.06, secs * 0.88 / lines.len().max(1) as f64);
    let start_of = |n: usize| if plain { Some(from + step * n as f64) } else { lines.get(n).and_then(|l| l.start) };
    let mut out = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let Some(start) = start_of(n) else { continue };
        let end = l.end.or(start_of(n + 1)).unwrap_or(start + 4.0).max(start + 0.3);
        let words: Vec<(f64, f64, String)> = if l.words.is_empty() {
            let said: Vec<&str> = l.text.split_whitespace().collect();
            // Sung over at most about a second a word, the rest of the line's time a rest.
            let each = ((end - start) / said.len().max(1) as f64).min(0.9);
            let at = |i: usize| start + each * i as f64;
            said.iter().enumerate().map(|(i, w)| (at(i), at(i + 1), (*w).to_string())).collect()
        } else {
            l.words
                .iter()
                .enumerate()
                .map(|(i, w)| {
                    let to = l.words.get(i + 1).map_or(end, |n| n.start).min(w.start + 2.5);
                    (w.start, to.max(w.start + 0.05), w.text.trim().to_string())
                })
                .collect()
        };
        if !words.is_empty() {
            out.push(words);
        }
    }
    out
}

/// What a song's lyrics are as last seen: how many lines, how many timed, and where they fall; a change
/// means they came or were timed meanwhile.
pub fn lyric_mark(lines: &[djsugar_engine::lyrics::Line]) -> (usize, usize, u64) {
    let timed = lines.iter().filter(|l| l.start.is_some()).count();
    let at =
        lines.iter().filter_map(|l| l.start).fold(0u64, |h, t| h.wrapping_mul(31).wrapping_add((t * 100.0) as u64));
    (lines.len(), timed, at)
}

/// Song files in the music folders: text files whose header names an audio file found beside them.
pub fn scan(roots: &[PathBuf]) -> Vec<Arc<SongFile>> {
    let mut found = Vec::new();
    let mut dirs: Vec<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for e in read.flatten() {
            let path = e.path();
            if path.is_dir() {
                if depth < 6 {
                    dirs.push((path, depth + 1));
                }
                continue;
            }
            if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("txt")) {
                continue;
            }
            let Ok(song) = songtxt::read(&path) else { continue };
            let audio = dir.join(&song.audio);
            if !song.audio.is_empty() && audio.is_file() {
                found.push(Arc::new(SongFile { audio, song }));
            }
        }
    }
    found.sort_by(|a, b| (&a.song.artist, &a.song.title).cmp(&(&b.song.artist, &b.song.title)));
    found
}

/// The karaoke pages in `r`: a phone being a mic, the song being sung, the scores, the party or the songs.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    s.games.karaoke.frame += 1;
    if s.games.karaoke.mic.is_some() || s.games.karaoke.mic_finding.is_some() {
        party::be_mic(p, s, r);
    } else if s.games.karaoke.check.is_some() {
        party::mic_check(p, s, r);
    } else if s.games.karaoke.sing.is_some() {
        stage::draw(p, s, r);
    } else if s.games.karaoke.fetch.is_some() {
        look::ground(p, r, 1.0);
        lead::draw(p, s, r);
    } else if !s.games.karaoke.results.is_empty() {
        results::draw(p, s, r);
    } else if s.games.karaoke.page == Page::Party {
        party::draw(p, s, r);
    } else {
        home::draw(p, s, r);
    }
}

/// This device's address on the local network, for phones to be told.
pub fn local_address() -> Option<String> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.168.255.255", 9)).ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::games::Tap as G;
    use crate::state::Target;

    const SONG: &str = "#TITLE:Midnight Lanterns\n#ARTIST:The Night Owls\n#BPM:240\n: 0 4 0 Dash\n: 4 4 2 ing \n: 8 4 4 through \n: 12 6 5 the \n* 18 8 7 snow\n- 30\n: 32 4 4 In \n: 36 4 2 a \n: 40 6 0 one \n: 46 4 2 horse \n: 50 8 4 o\n: 58 4 4 pen \n: 62 6 2 sleigh\n- 72\n: 74 4 0 O'er \n: 78 4 0 the \n: 82 6 7 fields \n: 88 8 5 we \n: 96 6 4 go\nE";

    fn singing(singers: usize) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Games;
        s.games_tap(G::Open(0));
        for _ in 1..singers {
            s.games_tap(G::Karaoke(Tap::AddSinger));
        }
        let song = songtxt::parse(SONG).expect("reads");
        s.games.karaoke.files = vec![Arc::new(SongFile { audio: "/nowhere/t.ogg".into(), song })];
        s.games.karaoke.files_scanned = true;
        s.games_tap(G::Karaoke(Tap::SingFile(0)));
        s
    }

    /// Sung up to `at`: on the note mostly, a little sharp now and then.
    fn sung_to(s: &mut State, at: f64) {
        let g = s.games.karaoke.sing.as_mut().expect("singing");
        g.started = true;
        g.at = at;
        g.status.clear();
        for (n, part) in g.parts.iter_mut().enumerate() {
            let mut t = (at - TRAIL).max(0.0);
            while t < at {
                let pitch =
                    part.scorer.lines().iter().flat_map(|l| l.notes.iter()).find(|x| t >= x.start && t < x.end());
                let wobble = ((t * 7.0).sin() * 0.25) as f32 + n as f32 * 0.4;
                let pitch = pitch.map(|x| x.pitch as f32 + wobble);
                if let Some(j) = part.scorer.frame(t, pitch) {
                    part.trail.push_back((t, j.shown, j.credit));
                    state_judged(part, &j, at);
                }
                t += 0.01;
            }
            part.level = 0.08;
        }
    }

    fn state_judged(part: &mut Part, j: &djsugar_engine::karaoke::score::Judged, at: f64) {
        part.streak += u32::from(j.credit >= 0.5 && j.note == 0);
        part.rated = Some((at - 0.2, 0));
    }

    #[test]
    fn the_pages_answer_their_taps() {
        let mut s = singing(1);
        assert!(s.games.karaoke.sing.is_some(), "a song file sings at once");
        s.games_tap(G::Karaoke(Tap::Pause));
        assert!(s.games.karaoke.sing.as_ref().is_some_and(|g| g.paused));
        s.games_tap(G::Karaoke(Tap::SetKey(3)));
        s.games_tap(G::Karaoke(Tap::SetTempo(-2)));
        s.games_tap(G::Karaoke(Tap::SetDelay(5)));
        s.games_tap(G::Karaoke(Tap::SetFx(Slider::Tune, 10)));
        s.games_tap(G::Karaoke(Tap::Hear));
        assert!(s.games.karaoke.hear, "the voices are heard back");
        assert_eq!((s.games.karaoke.fx.tune, Slider::Tune.now(&s.games.karaoke)), (0.5, 10));
        assert_eq!((s.games.karaoke.key, s.games.karaoke.tempo), (3, -2));
        assert!((s.games.karaoke.delay - 0.1).abs() < 1e-9);
        s.games_tap(G::Karaoke(Tap::Stop));
        assert_eq!(s.games.karaoke.recent.len(), 1);
        s.games_tap(G::Karaoke(Tap::Again));
        assert!(s.games.karaoke.sing.is_some(), "the same song again");
    }

    #[test]
    fn a_slider_follows_the_finger_along_it() {
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        let mut p = Painter::new(sugar_ui::Fonts::new(font));
        let mut s = singing(1);
        s.games_tap(G::Karaoke(Tap::Pane(Pane::Song as u8)));
        p.begin(1.0);
        crate::sugar::paint(&mut p, &mut s, 1920.0, 1080.0);
        let t = crate::state::Target::Games(G::Karaoke(Tap::Slide(Slider::Key)));
        let r = s.hits.iter().find(|h| h.target == t).expect("the key's slider").rect;
        assert!(r.h >= 48.0, "{r:?}");
        let y = r.y + r.h * 0.5;
        s.pointer_down(7, r.x + r.w * 0.5, y);
        assert_eq!(s.games.karaoke.key, 0);
        s.pointer_move(7, r.x + r.w, y);
        assert_eq!(s.games.karaoke.key, 12);
        s.pointer_move(7, r.x - 30.0, y);
        assert_eq!(s.games.karaoke.key, -12);
        s.pointer_up(7, y);
    }

    #[test]
    fn the_home_page_scrolls_under_a_finger_and_a_still_tap_sings() {
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        let mut p = Painter::new(sugar_ui::Fonts::new(font));
        let mut s = singing(1);
        s.games_tap(G::Karaoke(Tap::Stop));
        s.games_tap(G::Karaoke(Tap::Done));
        p.begin(1.0);
        crate::sugar::paint(&mut p, &mut s, 412.0, 915.0);
        let t = crate::state::Target::Games(G::Karaoke(Tap::SingFile(0)));
        let r = s.hits.iter().find(|h| h.target == t).expect("the song's cover").rect;
        let (x, y) = (r.x + 20.0, r.y + 20.0);
        s.pointer_down(3, x, y);
        assert!(s.games.karaoke.sing.is_none(), "not on the press");
        s.pointer_move(3, x, y - 200.0);
        assert!(s.games.karaoke.scroll.at > 30.0);
        s.pointer_up(3, y - 200.0);
        assert!(s.games.karaoke.sing.is_none(), "a drag sings nothing");
        s.games.karaoke.scroll = Default::default();
        p.begin(1.0);
        crate::sugar::paint(&mut p, &mut s, 412.0, 915.0);
        s.pointer_down(4, x, y);
        s.pointer_up(4, y);
        assert!(s.games.karaoke.sing.is_some(), "a still tap sings");
    }

    #[test]
    fn every_page_draws_at_phone_and_desktop_sizes_with_targets_a_finger_can_hit() {
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        let mut p = Painter::new(sugar_ui::Fonts::new(font));
        for (w, h) in [(412.0, 915.0), (915.0, 412.0), (1920.0, 1080.0)] {
            for page in 0..4 {
                let mut s = singing(2);
                match page {
                    0 => sung_to(&mut s, 3.4),
                    1 => s.games_tap(G::Karaoke(Tap::Stop)),
                    2 => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                    }
                    _ => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                        s.games_tap(G::Karaoke(Tap::Party(true)));
                    }
                }
                p.begin(1.0);
                crate::sugar::paint(&mut p, &mut s, w, h);
                let small = s
                    .hits
                    .iter()
                    .filter(|h| matches!(h.target, crate::state::Target::Games(_)))
                    .find(|h| h.rect.w.min(h.rect.h) < 40.0);
                assert!(small.is_none(), "page {page} at {w}x{h}: {small:?}");
            }
        }
    }

    #[test]
    fn the_home_page_scrolls_a_thousand_songs_drawing_only_those_in_sight() {
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        let mut p = Painter::new(sugar_ui::Fonts::new(font));
        let mut s = singing(2);
        s.games_tap(G::Karaoke(Tap::Stop));
        s.games_tap(G::Karaoke(Tap::Done));
        let f = s.games.karaoke.files[0].clone();
        s.games.karaoke.files = (0..40).map(|_| f.clone()).collect();
        for n in 0..1000 {
            s.entries.push(crate::library::file(format!("/m/{n}.mp3").into(), &format!("Song {n}"), "Artist", "m"));
        }
        s.search(String::new());
        streamed(&mut s, "");
        s.query.clear();
        let (w, h) = (412.0, 915.0);
        let mut frames = Vec::new();
        let mut most = 0;
        s.pointer_down(3, 200.0, 800.0);
        for i in 0..240 {
            if i == 120 {
                // Far down the list, a finger on it again.
                s.pointer_up(3, 80.0);
                s.games.karaoke.scroll.at = 20_000.0;
                s.pointer_down(3, 200.0, 800.0);
            }
            s.pointer_move(3, 200.0, 800.0 - (i % 120) as f32 * 6.0);
            let t = std::time::Instant::now();
            s.tick();
            p.begin(2.6);
            crate::sugar::paint(&mut p, &mut s, w, h);
            frames.push(t.elapsed());
            let tiles =
                s.hits.iter().filter(|h| matches!(h.target, Target::Games(G::Karaoke(Tap::SingEntry(_))))).count();
            most = most.max(tiles);
        }
        assert!(s.games.karaoke.scroll.at > 20_500.0, "it scrolled: {}", s.games.karaoke.scroll.at);
        // Three across, rows of about 170 points: the five a screen holds and the two cut at its edges.
        assert!(most <= 3 * 7, "{most} covers laid out");
        frames.sort();
        let mid = frames[frames.len() / 2];
        assert!(mid < std::time::Duration::from_millis(4), "a frame takes {mid:?}");
    }

    #[test]
    fn a_flung_list_is_drawn_every_refresh_and_moves_evenly_until_it_stops() {
        let mut s = singing(2);
        s.games_tap(G::Karaoke(Tap::Stop));
        s.games_tap(G::Karaoke(Tap::Done));
        assert!(!s.pace().touch, "the page at rest asks for every frame");
        s.games.karaoke.scroll.max = 1e6;
        s.games.karaoke.scroll.fling(3000.0);
        let (dt, mut last, mut step, mut frames) = (1.0 / 120.0, 0.0f32, f32::MAX, 0);
        while s.games.karaoke.scroll.moving() {
            assert!(s.pace().touch, "frame {frames} of the glide paced as still");
            assert_eq!(s.pace().gap().0, std::time::Duration::ZERO);
            s.games.karaoke.scroll.step(dt);
            let d = s.games.karaoke.scroll.at - last;
            // Each frame moves on a little less than the one before: no jump, no stall.
            assert!(d >= 0.0 && d <= step + 1e-3 && d < 3000.0 * dt + 1e-3, "frame {frames} moved {d} after {step}");
            (last, step, frames) = (s.games.karaoke.scroll.at, d, frames + 1);
        }
        assert!(frames > 60, "the glide lasted only {frames} frames");
        assert!(!s.pace().touch, "the glide over, the page still asks for every frame");
    }

    #[test]
    fn the_mix_pane_has_a_touch_for_every_level() {
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        let mut p = Painter::new(sugar_ui::Fonts::new(font));
        let mut s = singing(2);
        sung_to(&mut s, 3.0);
        s.games_tap(G::Karaoke(Tap::Mixer));
        p.begin(2.6);
        crate::sugar::paint(&mut p, &mut s, 412.0, 915.0);
        for which in [Slider::Gain(0), Slider::Gain(1), Slider::Monitor, Slider::Music, Slider::Reverb] {
            let t = Target::Games(G::Karaoke(Tap::Slide(which)));
            let r = s.hits.iter().find(|h| h.target == t).unwrap_or_else(|| panic!("{which:?} laid out")).rect;
            assert!(r.h >= 48.0 && r.y + r.h <= 915.0, "{which:?} at {r:?}");
        }
        let hear = s.hits.iter().find(|h| h.target == Target::Games(G::Karaoke(Tap::Hear))).expect("the mute");
        assert!(hear.rect.h >= 48.0);
    }

    /// The home page with many covers, scrolled `by` points down.
    fn scrolled_home(by: f32) -> State {
        let mut s = singing(1);
        s.games_tap(G::Karaoke(Tap::Stop));
        s.games_tap(G::Karaoke(Tap::Done));
        let f = s.games.karaoke.files[0].clone();
        s.games.karaoke.files = (0..40).map(|_| f.clone()).collect();
        s.games.karaoke.scroll.max = 1e6;
        s.games.karaoke.scroll.at = by;
        s
    }

    /// The S23 Ultra's 3088x1440 on its side at 3.5 pixels a point, and a small phone on its side.
    const PHONES: [(f32, f32); 2] = [(882.0, 411.0), (780.0, 360.0)];

    #[test]
    fn scrolled_covers_and_glows_stay_out_of_the_nav_and_the_header() {
        for (w, h) in PHONES {
            let Some(at_top) = pixels(&mut scrolled_home(0.0), (w, h, 3.5)) else { return };
            let scrolled = pixels(&mut scrolled_home(700.0), (w, h, 3.5)).expect("drawn once");
            let mut games = scrolled_home(0.0);
            games.games.open = None;
            let games = pixels(&mut games, (w, h, 3.5)).expect("drawn once");
            let mut s = scrolled_home(0.0);
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            p.begin(3.5);
            crate::sugar::paint(&mut p, &mut s, w, h);
            let back = s.hits.iter().find(|h| h.target == Target::Games(G::Back)).expect("the way back").rect;
            let (nav, header) = (((back.y - 4.0) * 3.5) as usize, ((back.y - 4.0 + home::BAR) * 3.5) as usize);
            let row = (w * 3.5) as usize * 3;
            assert!(nav > 0, "a nav above the page at {w}x{h}");
            // From the row under the nav's edge: Windows' software GPU (WARP) covers the bar's top row a hair short
            // of whole, so what lies under it moves that one row by a level of 255 (seen at 411x882).
            let below = (nav + 1) * row;
            assert!(
                scrolled[below..header * row] == at_top[below..header * row],
                "covers drawn over the header at {w}x{h}"
            );
            assert!(at_top[..nav * row] == games[..nav * row], "the page's light over the nav at {w}x{h}");
        }
    }

    /// Songs the streaming services found for `q`, each with a picture, as the search kept apart has them.
    fn streamed(s: &mut State, q: &str) {
        s.query = q.into();
        s.games.karaoke.asked = q.into();
        let names = [("Night Drive", "Neon Coast"), ("Nightcall", "Velvet Arcade"), ("Midnight City", "Lumen")];
        let a = &mut s.hub.apart;
        for (n, (title, artist)) in names.iter().cycle().take(6).enumerate() {
            let id = format!("hit{n}");
            let hue = n as f32 / 6.0;
            let rgba: Vec<u8> = (0..64 * 64)
                .flat_map(|i| {
                    let (x, y) = ((i % 64) as f32 / 64.0, (i / 64) as f32 / 64.0);
                    let t = (hue + x * 0.3 + y * 0.2).fract();
                    [(255.0 * t) as u8, (90.0 + 120.0 * y) as u8, (255.0 * (1.0 - t)) as u8, 255]
                })
                .collect();
            let cover = djsugar_engine::cover::Cover { width: 64, height: 64, rgba };
            a.thumbs.extend(crate::state::Art::square(&id, &cover, 64).map(|art| (id.clone(), art)));
            a.hits.push(sugar_net::Hit { id, title: (*title).into(), artist: (*artist).into(), ..Default::default() });
        }
    }

    /// The pages as pictures, written where KARAOKE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("KARAOKE_SHOTS") else { return };
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap();
        for (w, h, scale) in
            [(890.0f32, 415.0f32, 2.6), (800.0, 360.0, 2.0), (1920.0, 1080.0, 1.0), (1366.0, 768.0, 1.0)]
        {
            let names = [
                "sing",
                "duet",
                "results",
                "home",
                "party",
                "panel",
                "loading",
                "mic",
                "streamed",
                "getting",
                "stuck",
                "countdown",
                "fetching",
            ];
            for (n, name) in names.iter().enumerate() {
                let mut s = singing(if n == 1 || n == 2 { 3 } else { 1 });
                match n {
                    0 | 1 => sung_to(&mut s, 3.4),
                    2 => {
                        sung_to(&mut s, 12.0);
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games.karaoke.results_at = 0;
                        s.games.karaoke.frame = 400;
                    }
                    3 => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                        let f = s.games.karaoke.files[0].clone();
                        s.games.karaoke.files = (0..9).map(|_| f.clone()).collect();
                    }
                    4 => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                        s.games_tap(G::Karaoke(Tap::Party(true)));
                    }
                    5 => {
                        sung_to(&mut s, 5.0);
                        s.games.karaoke.panel = true;
                    }
                    7 => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                        let mut c = MicCheck::new();
                        (c.level, c.pitch, c.samples) = (0.09, Some((64.18, 0)), 48_000);
                        s.games.karaoke.check = Some(c);
                    }
                    8 => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                        streamed(&mut s, "night");
                    }
                    9..=11 => {
                        let e =
                            crate::library::file("/nowhere/t.ogg".into(), "Midnight Lanterns", "The Night Owls", "");
                        s.decks[0].loaded = Some(crate::state::Loaded::drawn(e, 180, Default::default()));
                        s.decks[0].loading = false;
                        let g = s.games.karaoke.sing.as_mut().expect("singing");
                        let now = crate::clock::now();
                        g.lead = match n {
                            9 => Lead::Getting { asked: Some(now), split: 0.42, out: None },
                            10 => Lead::Stuck("Taking the voice out is slow here: 63% after a minute.".into()),
                            _ => Lead::Counting {
                                from: now - std::time::Duration::from_millis(1300),
                                beat: 1.0,
                                start: 0.0,
                            },
                        };
                    }
                    12 => {
                        s.games_tap(G::Karaoke(Tap::Stop));
                        s.games_tap(G::Karaoke(Tap::Done));
                        streamed(&mut s, "night");
                        s.games.karaoke.fetch = Some(("hit1".into(), "Nightcall".into(), 0));
                        s.hub.fetching.push(("hit1".into(), 0, 0.37));
                    }
                    _ => {}
                }
                shot(&mut s, (w, h, scale), &dir.join(format!("{name}-{w}x{h}.ppm")));
            }
        }
        for (w, h) in PHONES {
            shot(&mut scrolled_home(700.0), (w, h, 3.5), &dir.join(format!("scrolled-{w}x{h}.ppm")));
        }
    }

    /// The app drawn at `w` by `h` points, `scale` pixels a point, as rows of RGB; none with no GPU.
    fn pixels(s: &mut State, (w, h, scale): (f32, f32, f32)) -> Option<Vec<u8>> {
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        let mut p = Painter::new(sugar_ui::Fonts::new(font).with_spare(crate::spare_font));
        let mut r = sugar_ui::Renderer::offscreen((w * scale) as u32, (h * scale) as u32).ok()?;
        p.begin(scale);
        crate::sugar::paint(&mut p, s, w, h);
        let ground = p.ground();
        r.render(&mut p, ground);
        let mut out = Vec::new();
        r.read(|px| {
            for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                for b in row[..px.width as usize * 4].chunks(4) {
                    out.extend_from_slice(&[b[2], b[1], b[0]]);
                }
            }
        });
        Some(out)
    }

    /// The app drawn as in `pixels`, written to `to` as a PPM.
    pub(crate) fn shot(s: &mut State, (w, h, scale): (f32, f32, f32), to: &std::path::Path) {
        let rgb = pixels(s, (w, h, scale)).expect("a software GPU");
        let mut out = format!("P6\n{} {}\n255\n", (w * scale) as u32, (h * scale) as u32).into_bytes();
        out.extend(rgb);
        std::fs::write(to, out).unwrap();
    }
}
