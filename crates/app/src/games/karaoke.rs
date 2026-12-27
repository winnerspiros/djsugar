//! Karaoke in the Games tab: singers with their microphones or phones, a queue of songs, then the song sung
//! with its voice taken out, the melody's notes and each singer's pitch line over the words, and the scores.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use djsugar_engine::karaoke::lan;
use djsugar_engine::karaoke::melody::{Kind, Line};
use djsugar_engine::karaoke::pitch::Live;
use djsugar_engine::karaoke::score::{Level, Scorer, Totals};
use djsugar_engine::karaoke::songtxt;
use djsugar_engine::karaoke::voice::Voice;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::Tap as GameTap;
use crate::library::Entry;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme::{self, ACCENT, DIM, FAINT, TEXT};

/// The singers' colours, in seat order.
pub const COLOURS: [u32; 6] =
    [rgb(0x4a9eff), rgb(0xff4fa8), rgb(0x30c158), rgb(0xffa23a), rgb(0xb36bff), rgb(0x2ad4d4)];
const GOLD: u32 = rgb(0xffd23a);
/// The least height of anything tapped.
const TOUCH: f32 = 48.0;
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
    Tempo(i8),
    /// The song's own voice kept faintly to sing along to, or taken out whole.
    Guide,
    /// Takes saved as the voice alone, or over the song.
    VoiceOnly,
    Calibrate,
    /// Phones on this network may join as microphones.
    Room,
    /// This device is a microphone for a room on the network.
    BeMic,
    QueuePlaying,
    QueueFile(u16),
    /// The song files' page, a step back or on.
    FilePage(i8),
    Unqueue(u8),
    Sing(u8),
    Stop,
    Done,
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
    pub colour: u32,
    /// The song file's part sung (0, or 1 for the second singer of a duet).
    pub part: usize,
    pub scorer: Scorer,
    pub voice: Option<Voice>,
    pub live: Live,
    /// The voice as it came in at `rate`, saved as the take.
    pub take: Vec<f32>,
    pub rate: u32,
    /// The take's length, the song's seconds and its speed as each batch of voice came in.
    pub marks: Vec<(usize, f64, f64)>,
    /// Recent frames: song seconds, pitch drawn and how well it was sung.
    pub trail: VecDeque<(f64, f32, f32)>,
    pub level: f32,
}

/// A song being sung.
pub struct Sing {
    pub deck: usize,
    pub title: String,
    pub parts: Vec<Part>,
    /// Each part's lines, as drawn.
    pub lines: Vec<Vec<Line>>,
    /// The melody being worked out from the vocal stem, with the words to lay over it.
    pub melody: Option<Receiver<Result<Vec<djsugar_engine::karaoke::melody::Note>, String>>>,
    pub words: Vec<Vec<(f64, f64, String)>>,
    pub status: String,
    pub started: bool,
    /// Ticks waited for the stems, and whether the notes came from a song file.
    pub waited: u32,
    pub from_file: bool,
    /// The song's seconds as last seen, and when the deck was last heard playing.
    pub at: f64,
    pub idle: u32,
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
    pub file_page: usize,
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
    pub sing: Option<Sing>,
    pub results: Vec<Score>,
    pub note: Option<String>,
}

/// The tempo moves by this share a step, and goes this many steps either way.
pub const TEMPO_STEP: f64 = 0.02;
pub const TEMPO_STEPS: i8 = 4;

impl Karaoke {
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

/// Word times from timed lyrics: each word runs to the next one, the last to the line's end.
pub fn words_of(lines: &[djsugar_engine::lyrics::Line]) -> Vec<Vec<(f64, f64, String)>> {
    let mut out = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let next = lines.get(n + 1).and_then(|l| l.start);
        let end = l.end.or(next).unwrap_or(l.start.unwrap_or(0.0) + 4.0);
        let words: Vec<(f64, f64, String)> = l
            .words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let to = l.words.get(i + 1).map_or(end, |n| n.start).min(w.start + 2.5);
                (w.start, to.max(w.start + 0.05), w.text.trim().to_string())
            })
            .collect();
        if !words.is_empty() {
            out.push(words);
        }
    }
    out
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

fn tap(t: Tap) -> Target {
    Target::Games(GameTap::Karaoke(t))
}

fn button(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Tap) {
    theme::labelled(p, r, label, 15.0, on, s.pressed(tap(t)), ACCENT);
    hit(s, r, tap(t));
}

fn heading(p: &mut Painter, x: f32, y: f32, text: &str) {
    p.text(x, y, theme::style(13.0, Weight::Bold, DIM), text);
}

/// The karaoke pages in `r`: the lobby, the song being sung, or the scores.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
    if s.games.karaoke.sing.is_some() {
        sing(p, s, r);
    } else if !s.games.karaoke.results.is_empty() {
        results(p, s, r);
    } else {
        lobby(p, s, r);
    }
}

/// Singers and settings, then the queue and the songs to add: side by side when wide, one under the other else.
fn lobby(p: &mut Painter, s: &mut State, r: Rect) {
    let pad = 16.0;
    let wide = r.w >= 760.0;
    let col = if wide { (r.w - pad * 3.0) * 0.5 } else { r.w - pad * 2.0 };
    let x0 = r.x + pad;
    let mut y = r.y + 12.0;
    let k = &s.games.karaoke;
    let singers = k.singers.clone();
    heading(p, x0, y + 14.0, "SINGERS");
    y += 24.0;
    for (i, g) in singers.iter().enumerate() {
        let c = COLOURS[i % COLOURS.len()];
        let row = Rect::new(x0, y, col, TOUCH);
        p.rect(row.x, row.y + 12.0, 6.0, TOUCH - 24.0, 3.0, c);
        let name = Rect::new(row.x + 14.0, row.y, (col * 0.42).max(100.0), TOUCH);
        p.text_in(name.x, name.y + 30.0, name.w - 6.0, theme::style(16.0, Weight::Semibold, TEXT), &g.name);
        hit(s, name, tap(Tap::Rename(i as u8)));
        let x = Rect::new(row.x + row.w - TOUCH, row.y, TOUCH, TOUCH);
        let input = Rect::new(name.x + name.w, row.y + 4.0, x.x - name.x - name.w - 6.0, TOUCH - 8.0);
        button(p, s, input, &input_label(&g.input), false, Tap::Input(i as u8));
        button(p, s, Rect::new(x.x, x.y + 4.0, x.w, x.h - 8.0), "x", false, Tap::RemoveSinger(i as u8));
        y += TOUCH + 4.0;
    }
    let half = (col - 8.0) * 0.5;
    if singers.len() < COLOURS.len() {
        button(p, s, Rect::new(x0, y, half, TOUCH), "+ Singer", false, Tap::AddSinger);
    }
    let room_on = s.games.karaoke.room.is_some();
    button(p, s, Rect::new(x0 + half + 8.0, y, half, TOUCH), "Phones as mics", room_on, Tap::Room);
    y += TOUCH + 6.0;
    if room_on {
        let at = local_address().unwrap_or_else(|| "this network".into());
        let msg = format!("On a phone: Games, Karaoke, Be a mic ({at})");
        p.text_in(x0, y + 14.0, col, theme::style(12.5, Weight::Regular, DIM), &msg);
        y += 22.0;
    }
    y += 8.0;
    heading(p, x0, y + 14.0, "SINGING");
    y += 24.0;
    let third = (col - 16.0) / 3.0;
    for (n, l) in Level::ALL.iter().enumerate() {
        let on = s.games.karaoke.level == *l;
        button(p, s, Rect::new(x0 + n as f32 * (third + 8.0), y, third, TOUCH), l.name(), on, Tap::Level(n as u8));
    }
    y += TOUCH + 8.0;
    let k = &s.games.karaoke;
    let (key, tempo, guide, delay) = (k.key, k.tempo, k.guide, k.delay);
    y = stepper(p, s, Rect::new(x0, y, col, TOUCH), "Key", &format!("{key:+}"), Tap::Key(-1), Tap::Key(1)) + 8.0;
    let pct = format!("{:+}%", (f64::from(tempo) * TEMPO_STEP * 100.0).round());
    y = stepper(p, s, Rect::new(x0, y, col, TOUCH), "Tempo", &pct, Tap::Tempo(-1), Tap::Tempo(1)) + 8.0;
    button(p, s, Rect::new(x0, y, half, TOUCH), "Guide voice", guide, Tap::Guide);
    let cal = if s.games.karaoke.calibrating.is_some() {
        "Listening...".to_string()
    } else {
        format!("Delay {} ms", (delay * 1000.0).round())
    };
    button(p, s, Rect::new(x0 + half + 8.0, y, half, TOUCH), &cal, false, Tap::Calibrate);
    y += TOUCH + 8.0;
    let mic_on = s.games.karaoke.mic.is_some() || s.games.karaoke.mic_finding.is_some();
    let label = if s.games.karaoke.mic_finding.is_some() { "Finding a room..." } else { "Be a mic" };
    button(p, s, Rect::new(x0, y, half, TOUCH), label, mic_on, Tap::BeMic);
    let alone = s.games.karaoke.voice_only;
    button(p, s, Rect::new(x0 + half + 8.0, y, half, TOUCH), "Takes: voice only", alone, Tap::VoiceOnly);
    y += TOUCH + 8.0;
    if let Some(n) = &s.games.karaoke.note {
        p.text_in(x0, y + 16.0, col, theme::style(13.0, Weight::Regular, ACCENT), n);
        y += 26.0;
    }
    let (qx, qy) = if wide { (x0 + col + pad, r.y + 12.0) } else { (x0, y + 8.0) };
    queue(p, s, Rect::new(qx, qy, col, r.y + r.h - qy - 8.0));
}

/// A label with a value between a down and an up button.
fn stepper(p: &mut Painter, s: &mut State, r: Rect, label: &str, value: &str, down: Tap, up: Tap) -> f32 {
    p.text(r.x, r.y + 30.0, theme::style(15.0, Weight::Semibold, TEXT), label);
    let b = TOUCH;
    let up_r = Rect::new(r.x + r.w - b, r.y, b, b);
    let down_r = Rect::new(up_r.x - b - 70.0, r.y, b, b);
    button(p, s, down_r, "-", false, down);
    button(p, s, up_r, "+", false, up);
    theme::centred(p, Rect::new(down_r.x + b, r.y, 70.0, b), theme::style(15.0, Weight::Bold, TEXT), value);
    r.y + r.h
}

fn queue(p: &mut Painter, s: &mut State, r: Rect) {
    let mut y = r.y;
    heading(p, r.x, y + 14.0, "QUEUE");
    y += 24.0;
    let turns = s.games.karaoke.queue.clone();
    let names: Vec<String> = s.games.karaoke.singers.iter().map(|g| g.name.clone()).collect();
    if turns.is_empty() {
        p.text_in(r.x, y + 18.0, r.w, theme::style(13.0, Weight::Regular, FAINT), "Add a song below, then sing");
        y += 30.0;
    }
    for (i, t) in turns.iter().enumerate().take(6) {
        let who: Vec<&str> = t.singers.iter().filter_map(|&n| names.get(n).map(String::as_str)).collect();
        let row = Rect::new(r.x, y, r.w, TOUCH + 8.0);
        p.text_in(row.x, row.y + 20.0, row.w - 150.0, theme::style(15.0, Weight::Semibold, TEXT), &t.song.title());
        p.text_in(row.x, row.y + 40.0, row.w - 150.0, theme::style(12.0, Weight::Regular, DIM), &who.join(" & "));
        button(p, s, Rect::new(row.x + row.w - 146.0, row.y + 4.0, 90.0, TOUCH), "Sing", i == 0, Tap::Sing(i as u8));
        button(p, s, Rect::new(row.x + row.w - TOUCH, row.y + 4.0, TOUCH, TOUCH), "x", false, Tap::Unqueue(i as u8));
        y += TOUCH + 12.0;
    }
    y += 6.0;
    button(p, s, Rect::new(r.x, y, r.w, TOUCH), "+ The song on the deck", false, Tap::QueuePlaying);
    y += TOUCH + 12.0;
    heading(p, r.x, y + 14.0, "SONG FILES");
    y += 24.0;
    let files = s.games.karaoke.files.clone();
    if files.is_empty() {
        let msg = if s.games.karaoke.files_scanned { "No song files in the music folders" } else { "Looking..." };
        p.text_in(r.x, y + 18.0, r.w, theme::style(13.0, Weight::Regular, FAINT), msg);
        return;
    }
    let fit = (((r.y + r.h - y) / (TOUCH + 4.0)) as usize).saturating_sub(1).max(1);
    let pages = files.len().div_ceil(fit);
    let page = s.games.karaoke.file_page.min(pages - 1);
    for (n, f) in files.iter().enumerate().skip(page * fit).take(fit) {
        let row = Rect::new(r.x, y, r.w, TOUCH);
        let duet = if f.song.parts.len() > 1 { "  (duet)" } else { "" };
        let label = format!("{} - {}{duet}", f.song.artist, f.song.title);
        theme::control(p, row, 8.0, false, s.pressed(tap(Tap::QueueFile(n as u16))), ACCENT);
        p.text_in(row.x + 12.0, row.y + 30.0, row.w - 24.0, theme::style(14.0, Weight::Regular, TEXT), &label);
        hit(s, row, tap(Tap::QueueFile(n as u16)));
        y += TOUCH + 4.0;
    }
    if pages > 1 {
        let half = (r.w - 8.0) * 0.5;
        button(p, s, Rect::new(r.x, y, half, TOUCH), "Back", false, Tap::FilePage(-1));
        button(
            p,
            s,
            Rect::new(r.x + half + 8.0, y, half, TOUCH),
            &format!("{} / {pages}", page + 1),
            false,
            Tap::FilePage(1),
        );
    }
}

/// This device's address on the local network, for phones to be told.
fn local_address() -> Option<String> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.168.255.255", 9)).ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// The song being sung: scores on top, a lane of notes and pitch lines per part, the words, then the controls.
fn sing(p: &mut Painter, s: &mut State, r: Rect) {
    let Some(g) = &s.games.karaoke.sing else { return };
    let pad = 12.0;
    let at = g.at;
    p.text_in(r.x + pad, r.y + 26.0, r.w - pad * 2.0, theme::style(17.0, Weight::Bold, TEXT), &g.title);
    let chip_w = ((r.w - pad * 2.0) / g.parts.len().max(1) as f32).min(220.0);
    for (i, part) in g.parts.iter().enumerate() {
        let x = r.x + pad + i as f32 * chip_w;
        let t = part.scorer.totals();
        p.rect(x, r.y + 38.0, 6.0, 30.0, 3.0, part.colour);
        p.text_in(x + 12.0, r.y + 52.0, chip_w - 18.0, theme::style(13.0, Weight::Semibold, DIM), &part.name);
        let pts = format!("{}", t.points as i64);
        p.text(x + 12.0, r.y + 70.0, theme::style(17.0, Weight::Bold, part.colour), &pts);
        let lv = (part.level * 8.0).clamp(0.0, 1.0);
        p.rect(x + 12.0, r.y + 76.0, (chip_w - 30.0) * lv, 3.0, 1.5, part.colour);
    }
    let per_row = if r.w < 600.0 { 3 } else { 6 };
    let controls = (6 / per_row) as f32 * (TOUCH + 8.0) + pad;
    let top = r.y + 88.0;
    let room = r.y + r.h - controls - top;
    let lanes: Vec<usize> = {
        let mut l: Vec<usize> = g.parts.iter().map(|p| p.part).collect();
        l.sort_unstable();
        l.dedup();
        l
    };
    let words_h = (room * 0.3).clamp(60.0, 120.0);
    let lane_h = ((room - words_h * lanes.len() as f32) / lanes.len().max(1) as f32).max(60.0);
    let mut y = top;
    for &lane in &lanes {
        let lines = g.lines.get(lane).map(Vec::as_slice).unwrap_or(&[]);
        let current = lines.iter().position(|l| at < l.end() + 0.3).unwrap_or(lines.len());
        let line = lines.get(current);
        let rr = Rect::new(r.x + pad, y, r.w - pad * 2.0, lane_h - 8.0);
        p.outlined(rr.x, rr.y, rr.w, rr.h, 12.0, theme::PANEL, 1.0, theme::BORDER);
        if let Some(line) = line {
            notes(p, rr, line, at, g.parts.iter().filter(|p| p.part == lane), s.games.karaoke.key);
        } else if !g.status.is_empty() {
            theme::centred(p, rr, theme::style(14.0, Weight::Regular, DIM), &g.status);
        }
        let wr = Rect::new(r.x + pad, y + lane_h, r.w - pad * 2.0, words_h);
        words(p, wr, lines, current, at);
        y += lane_h + words_h;
    }
    let by = r.y + r.h - controls + 4.0;
    let bw = ((r.w - pad * 2.0 - 8.0 * (per_row - 1) as f32) / per_row as f32).min(150.0);
    let k = &s.games.karaoke;
    let (key, tempo, guide) = (k.key, k.tempo, k.guide);
    let row = [
        ("Stop".to_string(), Tap::Stop, false),
        (format!("Key ({key:+}) -"), Tap::Key(-1), false),
        ("Key +".to_string(), Tap::Key(1), false),
        (format!("Slow ({:+}%)", (f64::from(tempo) * TEMPO_STEP * 100.0).round()), Tap::Tempo(-1), false),
        ("Faster".to_string(), Tap::Tempo(1), false),
        ("Guide".to_string(), Tap::Guide, guide),
    ];
    for (n, (label, t, on)) in row.into_iter().enumerate() {
        let (cx, cy) = ((n % per_row) as f32, (n / per_row) as f32);
        button(p, s, Rect::new(r.x + pad + cx * (bw + 8.0), by + cy * (TOUCH + 8.0), bw, TOUCH), &label, on, t);
    }
}

/// A line's notes as bars over pitch rows across its time, golden ones gold, with each singer's line drawn over.
fn notes<'a>(p: &mut Painter, r: Rect, line: &Line, at: f64, parts: impl Iterator<Item = &'a Part>, key: i8) {
    let key = i32::from(key);
    let scored = || line.notes.iter().filter(|n| n.kind != Kind::Free);
    let lo = scored().map(|n| n.pitch).min().unwrap_or(60) + key - 3;
    let hi = scored().map(|n| n.pitch).max().unwrap_or(60) + key + 3;
    let rows = (hi - lo).max(8) as f32;
    let (t0, t1) = (line.start() - 0.3, line.end() + 0.3);
    let x_of = |t: f64| r.x + 10.0 + ((t - t0) / (t1 - t0)) as f32 * (r.w - 20.0);
    let y_of = |m: f32| r.y + r.h - 10.0 - (m - lo as f32) / rows * (r.h - 20.0);
    let bar = ((r.h - 20.0) / rows).clamp(6.0, 18.0);
    for n in &line.notes {
        let (x0, x1) = (x_of(n.start), x_of(n.end()));
        let y = y_of((n.pitch + key) as f32) - bar * 0.5;
        let colour = match n.kind {
            Kind::Golden => GOLD,
            Kind::Free => FAINT,
            _ => rgb(0x6a6a72),
        };
        let fill = if n.kind == Kind::Free { fade(colour, 0x40) } else { fade(colour, 0xb0) };
        p.rect(x0, y, (x1 - x0 - 2.0).max(3.0), bar, bar * 0.5, fill);
    }
    for part in parts {
        let mut last: Option<(f32, f32)> = None;
        for &(t, m, credit) in &part.trail {
            if t < t0 || t > t1 || !m.is_finite() {
                last = None;
                continue;
            }
            let pt = (x_of(t), y_of(m));
            let c = if credit >= 0.5 { part.colour } else { fade(part.colour, 0x70) };
            if let Some(l) = last.filter(|l| pt.0 - l.0 < 12.0) {
                p.line(l, pt, 3.0, c);
            }
            last = Some(pt);
        }
    }
    let x = x_of(at).clamp(r.x, r.x + r.w);
    p.rect(x - 1.0, r.y + 4.0, 2.0, r.h - 8.0, 1.0, fade(TEXT, 0x90));
}

/// The line being sung with its words filling in as they are sung, and the next line under it.
fn words(p: &mut Painter, r: Rect, lines: &[Line], current: usize, at: f64) {
    let big = theme::style((r.h * 0.3).clamp(18.0, 30.0), Weight::Bold, TEXT);
    let small = theme::style((r.h * 0.2).clamp(13.0, 20.0), Weight::Semibold, FAINT);
    if let Some(line) = lines.get(current) {
        let text = line.text();
        let w = p.text_width(big, &text).min(r.w);
        let mut x = r.x + (r.w - w) * 0.5;
        let y = r.y + r.h * 0.45;
        for n in &line.notes {
            if n.text == "~" {
                continue;
            }
            let colour = if at >= n.end() {
                ACCENT
            } else if at >= n.start {
                rgb(0xffb0d8)
            } else if n.kind == Kind::Golden {
                GOLD
            } else {
                TEXT
            };
            p.text(x, y, Style { colour, ..big }, &n.text);
            x += p.text_width(big, &n.text);
        }
    }
    if let Some(next) = lines.get(current + 1) {
        let text = next.text();
        let w = p.text_width(small, &text).min(r.w);
        p.text_in(r.x + (r.w - w) * 0.5, r.y + r.h * 0.85, r.w, small, &text);
    }
}

/// Each singer's points, rating and how they sang, with where the take was saved.
fn results(p: &mut Painter, s: &mut State, r: Rect) {
    let pad = 16.0;
    let all = s.games.karaoke.results.clone();
    p.text(r.x + pad, r.y + 34.0, theme::style(22.0, Weight::Bold, TEXT), "Scores");
    let wide = r.w >= 700.0;
    let per_row = if wide { all.len().clamp(1, 3) } else { 1 };
    let cw = (r.w - pad * (per_row as f32 + 1.0)) / per_row as f32;
    let ch = 190.0;
    for (i, res) in all.iter().enumerate() {
        let (cx, cy) = ((i % per_row) as f32, (i / per_row) as f32);
        let c = Rect::new(r.x + pad + cx * (cw + pad), r.y + 54.0 + cy * (ch + pad), cw, ch);
        p.outlined(c.x, c.y, c.w, c.h, 14.0, theme::PANEL, 1.0, theme::BORDER);
        p.rect(c.x + 14.0, c.y, c.w - 28.0, 3.0, 1.5, res.colour);
        p.text_in(c.x + 16.0, c.y + 30.0, c.w - 32.0, theme::style(16.0, Weight::Semibold, TEXT), &res.name);
        let pts = format!("{}", res.totals.points as i64);
        p.text(c.x + 16.0, c.y + 66.0, theme::style(30.0, Weight::Bold, res.colour), &pts);
        p.text(c.x + 16.0, c.y + 88.0, theme::style(13.0, Weight::Semibold, DIM), res.totals.rating());
        let t = &res.totals;
        for (n, (label, v)) in [("Pitch", t.pitch), ("Timing", t.timing), ("Rhythm", t.rhythm)].into_iter().enumerate()
        {
            let y = c.y + 104.0 + n as f32 * 18.0;
            p.text(c.x + 16.0, y + 10.0, theme::style(12.0, Weight::Regular, DIM), label);
            let bx = c.x + 80.0;
            let bw = c.w - 96.0;
            p.rect(bx, y + 3.0, bw, 6.0, 3.0, theme::WELL);
            p.rect(bx, y + 3.0, bw * v.clamp(0.0, 1.0) as f32, 6.0, 3.0, res.colour);
        }
        let gold = format!("Golden notes {} of {}", t.golden_hit, t.golden);
        p.text(c.x + 16.0, c.y + 170.0, theme::style(12.0, Weight::Regular, GOLD), &gold);
        if let Some(f) = res.saved.as_ref().and_then(|f| f.file_name()) {
            p.text_in(
                c.x + 16.0,
                c.y + 186.0,
                c.w - 32.0,
                theme::style(11.0, Weight::Regular, FAINT),
                &f.to_string_lossy(),
            );
        }
    }
    let rows = all.len().div_ceil(per_row) as f32;
    let y = (r.y + 54.0 + rows * (ch + pad)).min(r.y + r.h - TOUCH - pad);
    let more = !s.games.karaoke.queue.is_empty();
    let w = (r.w - pad * 3.0) * 0.5;
    button(p, s, Rect::new(r.x + pad, y, w, TOUCH), "Back", false, Tap::Done);
    if more {
        button(p, s, Rect::new(r.x + pad * 2.0 + w, y, w, TOUCH), "Next song", true, Tap::Sing(0));
    }
}
