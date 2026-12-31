use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use djsugar_engine::songmap::tests::{Part, part, song};
use djsugar_engine::songmap::{self, Known, RATE, SongMap};

use super::check::{Songs, check};
use super::export::{self, Exists, Format, Options, Part as What};
use super::render::{BLOCK, Renderer};
use super::*;
use crate::prepare::chem::Traits;
use crate::prepare::set::{Pick, Set, Song};

mod project;

/// Maps and stems as a test lays them out.
#[derive(Default)]
pub struct Fake {
    pub maps: HashMap<String, Arc<SongMap>>,
    pub stems: bool,
}

impl Songs for Fake {
    fn map(&self, path: &str) -> Option<Arc<SongMap>> {
        self.maps.get(path).cloned()
    }

    fn has_stems(&self, _: &str) -> bool {
        self.stems
    }
}

/// A fresh folder of its own: tests running at once with the same name do not clear each other's.
pub(crate) fn dir(name: &str) -> Temp {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("djsugar-mix-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Temp(d)
}

/// A folder taken away with what is in it once the test is done with it, passed or failed.
pub(crate) struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Temp {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Temp {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// A mono song as a 16-bit stereo WAV at the synthesiser's rate.
fn wav(path: &Path, mono: &[f32]) {
    let mut b = Vec::new();
    let data = (mono.len() * 4) as u32;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 1 | (2 << 16), RATE, RATE * 4, 4 | (16 << 16)] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for &x in mono {
        let v = ((x * 0.8).clamp(-1.0, 1.0) * 32767.0).round() as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

pub(crate) fn pop() -> Vec<Part> {
    vec![
        part(8, true, false, 0, None),
        part(8, true, true, 1, Some(62)),
        part(8, true, true, 2, Some(69)),
        part(8, true, true, 1, Some(62)),
        part(8, true, true, 2, Some(69)),
        part(8, true, false, 0, None),
    ]
}

pub(crate) fn beat() -> Vec<Part> {
    vec![
        part(8, true, false, 0, None),
        part(16, true, true, 1, None),
        part(16, true, true, 2, None),
        part(8, true, false, 0, None),
    ]
}

/// A song made, written and mapped: its pick for the builders.
pub(crate) fn made(d: &Path, name: &str, parts: &[Part], songs: &mut Fake) -> Pick {
    let mono = song(parts);
    let path = d.join(format!("{name}.wav"));
    wav(&path, &mono);
    let known = Known { grid: Some((120.0, 0.0)), downbeat_sure: true, ..Known::default() };
    let mut m = songmap::map(&mono, &known).unwrap();
    m.loudness = Some(-12.0);
    let p = path.to_string_lossy().to_string();
    songs.maps.insert(p.clone(), Arc::new(m.clone()));
    Pick {
        song: Song::new(&p, "Test", name),
        traits: Traits::of(&m, "Test", None),
        map: Some(Arc::new(m)),
        seconds: mono.len() as f64 / f64::from(RATE),
    }
}

fn rendered(mix: &Mix, songs: &dyn Songs, from: f64, to: f64) -> Vec<[f32; 2]> {
    let mut r = Renderer::new(mix, songs, from, None);
    let end = mix.frame(to);
    let mut out = Vec::new();
    let mut buf = vec![[0f32; 2]; BLOCK];
    while r.frame() < end {
        let n = ((end - r.frame()) as usize).min(BLOCK);
        r.next(&mut buf[..n]);
        out.extend_from_slice(&buf[..n]);
    }
    out
}

#[test]
fn every_edit_undoes_and_redoes() {
    let mut ms = Mixes::default();
    let m = ms.new_mix("one", 124.0);
    let lane = ms.add_lane(m, "A");
    ms.add_lane(m, "B");
    let at = ms.add_clip(m, lane, Clip::Song(SongClip::new("/a.mp3", "X", "Y", Span::Bars(0, 16), 0.0)));
    let at = ms.move_clip(at, 1, 4.3, false);
    assert_eq!(ms.mixes[m].lanes[1].clips[0].at(), 4.25, "snapped to the beat");
    ms.nudge(at, 1.0 / 64.0);
    assert!(ms.edit_song(at, |s| (s.stems, s.shift) = (VOCALS, -2)));
    assert!(!ms.edit_effect(at, |_| ()));
    assert!(ms.split(at, 12.0));
    ms.add_clip(m, 0, Clip::Effect(Move::EchoOut.clip(8.0, 1.0)));
    ms.add_clip(
        m,
        0,
        Clip::Sample(SampleClip { sound: Sound::Kit(0, 0), at: 0.0, gain_db: 0.0, pitch: 0.0, every: 1.0, times: 16 }),
    );
    ms.add_marker(m, 8.0, "drop");
    ms.add_master(m, Move::Riser.clip(4.0, 4.0));
    ms.set_tempo(
        m,
        vec![
            Point { bar: 0.0, value: 124.0, shape: Shape::Line },
            Point { bar: 8.0, value: 128.0, shape: Shape::Step },
        ],
    );
    ms.set_lane(m, 0, -3.0, true);
    ms.rename(m, "two");
    let full = ms.mixes.clone();
    let mut steps = 0;
    while ms.undo() {
        steps += 1;
    }
    assert_eq!(steps, 15);
    assert!(ms.mixes.is_empty());
    while ms.redo() {}
    assert_eq!(ms.mixes, full);
    let Clip::Song(a) = &ms.mixes[m].lanes[1].clips[0] else { panic!() };
    let Clip::Song(b) = &ms.mixes[m].lanes[1].clips[1] else { panic!() };
    assert_eq!((a.span, b.span, b.at), (Span::Bars(0, 8), Span::Bars(8, 16), a.at + 8.0));
}

#[test]
fn a_mix_survives_the_round_trip_as_text() {
    let mut m = Mix::new("Night\tout", 122.0);
    m.notes = "two\nlines".into();
    m.tempo.push(Point { bar: 16.0, value: 126.0, shape: Shape::Curve });
    let mut c = SongClip::new("/m/a.opus", "Άλκηστις", "Τίτλος", Span::Seconds(1.5, 30.25), 2.0);
    c.eq[0] =
        vec![Point { bar: 0.0, value: -26.0, shape: Shape::Step }, Point { bar: 4.0, value: 0.0, shape: Shape::Step }];
    c.filter = vec![Point { bar: 1.0, value: 0.5, shape: Shape::Line }];
    (c.fade_in, c.reverse, c.key_lock, c.loops, c.stems) =
        (Fade { bars: 2.0, shape: FadeShape::Fast }, true, false, 3, MUSIC);
    m.lanes.push(Lane { name: "A".into(), gain_db: -2.0, mute: false, clips: vec![Clip::Song(c)] });
    m.lanes.push(Lane {
        name: "B".into(),
        gain_db: 0.0,
        mute: true,
        clips: vec![
            Clip::Effect(Move::Cut.clip(3.0, 1.0)),
            Clip::Sample(SampleClip {
                sound: Sound::File("/s/clap.wav".into()),
                at: 1.0,
                gain_db: -6.0,
                pitch: 2.0,
                every: 0.5,
                times: 8,
            }),
        ],
    });
    m.master.push(Move::Brake.clip(30.0, 2.0));
    m.markers.push(Marker { bar: 16.0, text: "the drop".into() });
    let back = read(&write(std::slice::from_ref(&m)));
    m.name = "Night out".into();
    assert_eq!(back, vec![m]);
}

#[test]
fn a_kept_mix_with_a_damaged_rate_opens_at_a_rate_that_renders() {
    // A rate of 0 or one past any sound card divided by zero in the resampler and panicked in the effects.
    for rate in ["0", "4000000000"] {
        let back = read(&format!("djsugar-mixes 1\nmix\tm\t\t{rate}\t\t1\n"));
        assert_eq!(back[0].rate, 44_100, "{rate}");
        let mut fx = super::fx::Fx::new(Move::Brake.clip(0.0, 2.0), back[0].rate, 1);
        fx.process(&mut [[0.5; 2]; 64], 0.0, 0.01, 120.0);
    }
}

#[test]
fn bars_and_seconds_follow_a_changing_tempo() {
    let mut m = Mix::new("t", 120.0);
    assert!((m.seconds(4.0) - 8.0).abs() < 1e-9);
    m.tempo = vec![
        Point { bar: 0.0, value: 120.0, shape: Shape::Line },
        Point { bar: 4.0, value: 240.0, shape: Shape::Step },
    ];
    let want = 240.0 * 4.0 / 120.0 * 2f64.ln();
    assert!((m.seconds(4.0) - want).abs() < 1e-6, "{}", m.seconds(4.0));
    assert!((m.seconds(6.0) - want - 2.0).abs() < 1e-6);
    assert!((m.bar_at(m.seconds(5.5)) - 5.5).abs() < 1e-6);
}

#[test]
fn a_ready_mix_from_a_set_never_lays_a_voice_over_a_voice() {
    let d = dir("set");
    let mut songs = Fake::default();
    let a = made(&d, "first", &pop(), &mut songs);
    let b = made(&d, "second", &pop(), &mut songs);
    let mut set = Set::new("Friday");
    set.songs = vec![a.song.clone(), b.song.clone()];
    let pool = vec![a, b];
    let (mix, why) = build::from_set(&set, &pool, build::SetOptions::default());
    eprintln!("{why:?}");
    assert_eq!(mix.lanes.len(), 2);
    let Clip::Song(second) = &mix.lanes[1].clips[0] else { panic!() };
    assert!(second.at > 0.0 && second.at.fract() == 0.0, "the second song comes in on a bar: {}", second.at);
    let flags = check(&mix, &songs);
    assert!(!flags.iter().any(|f| f.what.contains("sings over")), "{flags:?}");
    assert!(why.iter().any(|w| w.contains("into")), "{why:?}");
    // The whole set rendered and exported: as long as the mix, sound all through, nothing past full scale.
    let mut mix = mix;
    mix.rate = RATE;
    let want = Renderer::new(&mix, &songs, 0.0, None).end as usize;
    let mut o = Options::new(d.join("out"));
    (o.format, o.cover) = (Format::Flac(16), false);
    let path = export::export(&mix, &songs, &o, &export::Job::default()).unwrap().remove(0);
    let got = read_back(&path);
    assert!(got.len().abs_diff(want) <= 1, "{} frames against {want}", got.len());
    assert!(got.iter().all(|f| f[0].is_finite() && f[0].abs() <= 1.0 && f[1].abs() <= 1.0));
    let mut r = Renderer::new(&mix, &songs, 0.0, None);
    let mut buf = vec![[0f32; 2]; BLOCK];
    let mut most = 0;
    while r.next(&mut buf) {
        most = most.max(r.songs_held());
    }
    assert!(most <= 2 && r.songs_held() == 0, "held {most}, {} at the end", r.songs_held());
    let bar = mix.frame(1.0) as usize;
    let quiet = got.chunks(bar).filter(|b| rms(b) < 1e-4).count();
    assert!(quiet <= 1, "{quiet} silent bars in the set");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_mashup_lays_the_voice_over_the_music_on_the_bars() {
    let d = dir("mash");
    let mut songs = Fake { stems: true, ..Fake::default() };
    let voice = made(&d, "sung", &pop(), &mut songs);
    let music = made(&d, "beat", &beat(), &mut songs);
    let props = build::mashups(&[&music, &voice], 7);
    assert!(!props.is_empty());
    assert!(props.windows(2).all(|w| w[0].score >= w[1].score));
    for p in &props {
        eprintln!("{:.2} {:?}", p.score, p.reasons);
        assert!(p.reasons[1].starts_with("sung gives the voice"), "{:?}", p.reasons);
        let music_map = songs.map(&music.song.path).unwrap();
        for c in &p.mix.lanes[1].clips {
            let Clip::Song(c) = c else { continue };
            assert_eq!(c.stems, VOCALS);
            assert!(
                music_map.sections.iter().any(|s| f64::from(s.bar) == c.at),
                "voice at bar {} not on a section",
                c.at
            );
        }
        assert!(!check(&p.mix, &songs).iter().any(|f| f.what.contains("sings over")));
    }
    assert_eq!(build::mashups(&[&music, &music], 1).len(), 0, "no voice, no mashup");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn partners_over_a_library_cost_a_few_milliseconds() {
    let d = dir("partners");
    let mut songs = Fake::default();
    let base = [made(&d, "sung", &pop(), &mut songs), made(&d, "beat", &beat(), &mut songs)];
    let pool: Vec<Pick> = (0..715)
        .map(|i| {
            let mut p = base[i % 2].clone();
            let mut m = (*p.map.clone().unwrap()).clone();
            m.bpm = 100.0 + (i % 40) as f32;
            m.key = Some(djsugar_engine::key::Key { tonic: (i % 12) as u8, minor: i % 3 == 0 });
            p.map = Some(Arc::new(m));
            p
        })
        .collect();
    let t = std::time::Instant::now();
    let best = build::partners(0, &pool, 10);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    eprintln!("partners over 715 songs: {ms:.2} ms, best {:?}", best.first());
    assert_eq!(best.len(), 10);
    assert!(ms < 50.0, "{ms} ms");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_clip_cut_on_a_bar_renders_the_same_samples_as_the_song() {
    let d = dir("join");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("j", 120.0);
    mix.rate = RATE;
    let p = &a.song.path;
    let whole = vec![Clip::Song(SongClip::new(p, "", "", Span::Bars(0, 16), 0.0))];
    let cut = vec![
        Clip::Song(SongClip::new(p, "", "", Span::Bars(0, 8), 0.0)),
        Clip::Song(SongClip::new(p, "", "", Span::Bars(8, 16), 8.0)),
    ];
    mix.lanes = vec![Lane { clips: whole, ..Lane::default() }];
    let one = rendered(&mix, &songs, 0.0, 16.0);
    mix.lanes = vec![Lane { clips: cut, ..Lane::default() }];
    let two = rendered(&mix, &songs, 0.0, 16.0);
    let src = sugar_decode::file(Path::new(p)).unwrap();
    let m = songs.map(p).unwrap();
    let from = (check::bar_start(&m, 0) * f64::from(RATE)).round() as usize;
    assert_eq!(one.len(), two.len());
    assert!(one == two, "the cut changes samples");
    assert!(one[..] == src.frames[from..from + one.len()], "the render is not the song");
    let _ = std::fs::remove_dir_all(d);
}

fn rms(x: &[[f32; 2]]) -> f32 {
    (x.iter().map(|f| f[0] * f[0]).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

#[test]
fn a_stretched_and_shifted_clip_keeps_its_level_and_length() {
    let d = dir("stretch");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("s", 126.0);
    mix.rate = RATE;
    let mut c = SongClip::new(&a.song.path, "", "", Span::Bars(8, 24), 0.0);
    c.shift = 2;
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    let out = rendered(&mix, &songs, 0.0, 17.0);
    let bar = mix.frame(1.0) as usize;
    let src = sugar_decode::file(Path::new(&a.song.path)).unwrap();
    let body = rms(&out[bar..15 * bar]);
    let want = rms(&src.frames[8 * 22_050 + 22_050..22 * 22_050]);
    let db = 20.0 * (body / want).log10();
    eprintln!("stretched level {db:+.2} dB against the song");
    assert!(db.abs() < 2.0, "{db} dB");
    assert!(rms(&out[16 * bar + 2_000..]) < 1e-6, "silent after the clip's 16 bars");
    let _ = std::fs::remove_dir_all(d);
}

fn read_back(path: &Path) -> Vec<[f32; 2]> {
    sugar_decode::file(path).unwrap().frames.to_vec()
}

#[test]
fn exports_read_back_as_rendered_to_their_bits() {
    let d = dir("export");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let b = made(&d, "beat", &beat(), &mut songs);
    let mut mix = Mix::new("Round trip", 120.0);
    mix.rate = RATE;
    let ca = SongClip::new(&a.song.path, "Artist A", "Song A", Span::Bars(0, 8), 0.0);
    let cb = SongClip::new(&b.song.path, "Artist B", "Song B", Span::Bars(0, 8), 6.0);
    mix.lanes = vec![
        Lane { clips: vec![Clip::Song(ca)], ..Lane::default() },
        Lane { clips: vec![Clip::Song(cb)], gain_db: -6.0, ..Lane::default() },
    ];
    let want = rendered(&mix, &songs, 0.0, 14.0);
    let mut o = Options::new(d.join("out"));
    (o.lufs, o.limiter, o.cover) = (None, false, false);
    for (format, lsb) in [
        (Format::Wav(32), 0.0),
        (Format::Wav(16), 2.0 / 32767.0),
        (Format::Wav(24), 2.0 / 8_388_607.0),
        (Format::Flac(16), 2.0 / 32767.0),
        (Format::Flac(24), 2.0 / 8_388_607.0),
    ] {
        o.format = format;
        let job = export::Job::default();
        let made = export::export(&mix, &songs, &o, &job).unwrap();
        let got = read_back(&made[0]);
        assert_eq!(got.len(), want.len(), "{format:?}");
        let worst =
            got.iter().zip(&want).map(|(g, w)| (g[0] - w[0]).abs().max((g[1] - w[1]).abs())).fold(0f32, f32::max);
        assert!(worst <= lsb + 1e-7, "{format:?}: off by {worst}");
        assert_eq!(job.progress(), 1.0);
        let cue = std::fs::read_to_string(made[0].with_extension("cue")).unwrap();
        assert!(cue.contains("INDEX 01 00:00:00") && cue.contains("INDEX 01 00:12:00"), "{cue}");
        let list = std::fs::read_to_string(made[0].with_extension("txt")).unwrap();
        assert!(list.starts_with("0:00 Artist A - Song A\n0:12 Artist B - Song B\n0:28 total"), "{list}");
    }
    let names: Vec<_> = std::fs::read_dir(d.join("out")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(!names.iter().any(|n| n.to_string_lossy().starts_with('.')), "no half files left: {names:?}");
    assert!(d.join("out/Round trip (2).wav").is_file(), "a second WAV is numbered");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn an_export_is_limited_to_its_loudness_and_the_same_twice() {
    let d = dir("loud");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("Loud", 120.0);
    mix.rate = RATE;
    let mut c = SongClip::new(&a.song.path, "", "", Span::Bars(8, 24), 0.0);
    c.gain_db = 6.0;
    mix.lanes = vec![
        Lane { clips: vec![Clip::Song(c.clone())], ..Lane::default() },
        Lane { clips: vec![Clip::Song(c)], ..Lane::default() },
    ];
    mix.master.push(Move::EchoOut.clip(14.0, 2.0));
    let mut o = Options::new(d.join("out"));
    (o.format, o.exists, o.cover, o.lufs) = (Format::Wav(32), Exists::Replace, false, Some(-14.0));
    let job = export::Job::default();
    let path = export::export(&mix, &songs, &o, &job).unwrap().remove(0);
    let first = read_back(&path);
    let path = export::export(&mix, &songs, &o, &job).unwrap().remove(0);
    let second = read_back(&path);
    assert!(first == second, "two renders differ");
    let peak = first.iter().map(|f| f[0].abs().max(f[1].abs())).fold(0f32, f32::max);
    let mut meter = djsugar_engine::loudness::LoudnessMeter::new(f64::from(RATE));
    first.iter().for_each(|f| meter.push(*f));
    let lufs = meter.finish().unwrap().lufs;
    eprintln!("limited: peak {:.2} dBFS, {lufs:.2} LUFS", 20.0 * peak.log10());
    assert!(peak <= 10f32.powf(-1.0 / 20.0) + 1e-4, "peak {peak}");
    assert!((lufs + 14.0).abs() < 1.0, "{lufs} LUFS");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn checks_say_what_is_wrong_in_words() {
    let d = dir("check");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    // The synthesised song's key is not sure enough to be found; give its map one so a shift can clash.
    let keyed = songs.maps.get_mut(&a.song.path).unwrap();
    Arc::make_mut(keyed).key = Some(djsugar_engine::key::Key { tonic: 0, minor: false });
    let mut mix = Mix::new("c", 120.0);
    let mut late = SongClip::new(&a.song.path, "", "pop", Span::Bars(40, 60), 0.0);
    late.stems = VOCALS;
    let sung = SongClip::new(&a.song.path, "", "pop", Span::Bars(8, 24), 0.0);
    let mut other = sung.clone();
    other.shift = 6;
    mix.lanes = vec![
        Lane { clips: vec![Clip::Song(late)], ..Lane::default() },
        Lane { clips: vec![Clip::Song(sung)], ..Lane::default() },
        Lane { clips: vec![Clip::Song(other)], ..Lane::default() },
    ];
    let flags = check(&mix, &songs);
    let says = |w: &str| flags.iter().any(|f| f.what.contains(w));
    assert!(says("past the end"), "{flags:?}");
    assert!(says("no stems kept"), "{flags:?}");
    assert!(says("sings over"), "{flags:?}");
    assert!(says("clash in key"), "{flags:?}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn ready_edits_loop_clean_parts() {
    let d = dir("edits");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let intro = build::intro_edit(&a, 16).unwrap();
    let Clip::Song(lp) = &intro.lanes[0].clips[0] else { panic!() };
    let Clip::Song(body) = &intro.lanes[0].clips[1] else { panic!() };
    assert!(body.at >= 16.0 && lp.loops >= 1);
    assert!(build::outro_edit(&a, 8).is_some());
    assert!(build::extend_loop(&a, 0, 4, 4).is_some());
    let (t, why) = build::transition(&a, &a, build::SetOptions::default()).unwrap();
    assert!(!why.is_empty() && t.lanes.len() == 2);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn an_export_too_long_says_so_and_writes_nothing() {
    let d = dir("long");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("long", 20.0);
    mix.rate = RATE;
    // At 20 bpm, bar 3000 is ten hours in.
    let c = SongClip::new(&a.song.path, "", "pop", Span::Seconds(0.0, 1.0), 3000.0);
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    let o = Options::new(d.join("out"));
    let e = export::export(&mix, &songs, &o, &export::Job::default()).unwrap_err();
    assert!(e.contains("hours"), "{e}");
    mix.rate = 0;
    assert!(export::export(&mix, &songs, &o, &export::Job::default()).unwrap_err().contains("rate"));
    let left = std::fs::read_dir(d.join("out")).map_or(0, Iterator::count);
    assert_eq!(left, 0, "nothing left in the folder");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_cancelled_export_stops_and_leaves_no_file() {
    let d = dir("cancel");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("cancel", 120.0);
    mix.rate = RATE;
    let c = SongClip::new(&a.song.path, "", "pop", Span::Bars(0, 48), 0.0);
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    let o = Options::new(d.join("out"));
    let job = export::Job::default();
    job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let e = export::export(&mix, &songs, &o, &job).unwrap_err();
    assert!(e.contains("cancel"), "{e}");
    let left: Vec<_> =
        std::fs::read_dir(d.join("out")).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn an_export_that_cannot_write_says_so_in_words() {
    let d = dir("nowrite");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("w", 120.0);
    mix.rate = RATE;
    let c = SongClip::new(&a.song.path, "", "pop", Span::Bars(0, 8), 0.0);
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    // The folder is a file: every write fails, as on a full disk.
    std::fs::write(d.join("out"), b"x").unwrap();
    let e = export::export(&mix, &songs, &Options::new(d.join("out")), &export::Job::default()).unwrap_err();
    assert!(e.contains("cannot make the folder"), "{e}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_resampler_keeps_a_tone_and_its_length() {
    use super::render::resample;
    let tone: Vec<[f32; 2]> = (0..44_100).map(|i| [(i as f32 * 0.0627).sin() * 0.5; 2]).collect();
    for to in [22_050, 48_000, 96_000] {
        let out = resample(&tone, 44_100, to);
        assert_eq!(out.len(), (44_100u64 * u64::from(to) / 44_100) as usize);
        let mid = &out[out.len() / 4..3 * out.len() / 4];
        let level = rms(mid) / rms(&tone[11_025..33_075]);
        assert!((level - 1.0).abs() < 0.01, "{to}: level {level}");
    }
}

/// The same minute with no stretch (the mix at the songs' own tempo): what the stretch costs.
#[test]
#[ignore = "a timing, run on its own"]
fn bench_a_minute_unstretched() {
    let d = dir("bench0");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let b = made(&d, "beat", &beat(), &mut songs);
    let mut mix = Mix::new("bench", 120.0);
    mix.rate = 44_100;
    let ca = SongClip::new(&a.song.path, "", "", Span::Bars(0, 32), 0.0);
    let cb = SongClip::new(&b.song.path, "", "", Span::Bars(0, 32), 0.0);
    mix.lanes = vec![
        Lane { clips: vec![Clip::Song(ca)], ..Lane::default() },
        Lane { clips: vec![Clip::Song(cb)], ..Lane::default() },
    ];
    let bars = mix.bar_at(60.0);
    let _ = rendered(&mix, &songs, 0.0, 1.0);
    let t = std::time::Instant::now();
    let _ = rendered(&mix, &songs, 0.0, bars);
    eprintln!("a minute of two lanes unstretched: {:.3} s", t.elapsed().as_secs_f64());
    let _ = std::fs::remove_dir_all(d);
}

/// Seconds to render a minute of two lanes, one stretched, with an echo: `cargo test ... -- --ignored bench`.
#[test]
#[ignore = "a timing, run on its own"]
fn bench_a_minute_of_two_lanes() {
    let d = dir("bench");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let b = made(&d, "beat", &beat(), &mut songs);
    let mut mix = Mix::new("bench", 126.0);
    mix.rate = 44_100;
    let ca = SongClip::new(&a.song.path, "", "", Span::Bars(0, 32), 0.0);
    let cb = SongClip::new(&b.song.path, "", "", Span::Bars(0, 32), 0.0);
    mix.lanes = vec![
        Lane { clips: vec![Clip::Song(ca), Clip::Effect(Move::EchoOut.clip(8.0, 1.0))], ..Lane::default() },
        Lane { clips: vec![Clip::Song(cb)], ..Lane::default() },
    ];
    let bars = mix.bar_at(60.0);
    let _ = rendered(&mix, &songs, 0.0, 1.0);
    let t = std::time::Instant::now();
    let out = rendered(&mix, &songs, 0.0, bars);
    let s = t.elapsed().as_secs_f64();
    eprintln!("a minute of two lanes (one stretched 5%, echo out, 44.1 kHz): {s:.3} s, {} frames", out.len());
    let _ = std::fs::remove_dir_all(d);
}

/// A real two-song mix: MIX_A and MIX_B (audio files), written to MIX_OUT as FLAC with its facts said.
#[test]
#[ignore = "needs real songs"]
fn a_real_mix_of_two_songs() {
    let (Ok(a), Ok(b)) = (std::env::var("MIX_A"), std::env::var("MIX_B")) else { return };
    let out = PathBuf::from(std::env::var("MIX_OUT").unwrap_or_else(|_| "/tmp".into()));
    let mut songs = Fake::default();
    let mut picks = Vec::new();
    for p in [&a, &b] {
        let m = songmap::map_file(Path::new(p), || true).unwrap();
        eprintln!("{p}: {}", songmap::describe(&m));
        songs.maps.insert(p.clone(), Arc::new(m.clone()));
        picks.push(Pick {
            song: Song::new(p, "Real", p),
            traits: Traits::of(&m, "Real", None),
            map: Some(Arc::new(m)),
            seconds: 0.0,
        });
    }
    let mut set = Set::new("Real mix");
    set.songs = picks.iter().map(|p| p.song.clone()).collect();
    let (mut mix, why) = build::from_set(&set, &picks, build::SetOptions { adventurous: 0.6, ..Default::default() });
    eprintln!("{why:?}\n{:?}", check(&mix, &songs));
    mix.rate = 44_100;
    let mut o = Options::new(out);
    (o.format, o.exists, o.cover) = (Format::Flac(16), Exists::Replace, false);
    let t = std::time::Instant::now();
    let path = export::export(&mix, &songs, &o, &export::Job::default()).unwrap().remove(0);
    let took = t.elapsed().as_secs_f64();
    let got = read_back(&path);
    let peak = got.iter().map(|f| f[0].abs().max(f[1].abs())).fold(0f32, f32::max);
    let mut meter = djsugar_engine::loudness::LoudnessMeter::new(44_100.0);
    got.iter().for_each(|f| meter.push(*f));
    let secs = got.len() as f64 / 44_100.0;
    eprintln!(
        "real mix {}: {secs:.1} s long, rendered in {took:.1} s, peak {:.2} dBFS, {:.2} LUFS",
        path.display(),
        20.0 * peak.log10(),
        meter.finish().map_or(-99.0, |l| l.lufs)
    );
    let _ = What::Whole;
}

#[test]
fn a_broken_mixes_file_opens_bounded() {
    let text = "djsugar-mixes 1\nmix\tm\t\t0\t0:NaN:s,inf:0:s\tx\nlane\tl\tNaN\t0\n\
        song\tp\ta\tt\ts5-5.2\tinf\t15\tNaN\t1:e\tNaN:l\t000\t0\t0\t\t\t\t\n\
        song\tp\ta\tt\tb9-3\t-4\t15\t0\t0:e\t0:e\t100\t0\t1\t\t\t\t\n\
        fx\techo\tNaN\t0\t\t0\tinf\nsample\tkit:0:0\t-1\t0\t0\tNaN\t0\nsong\tshort\nlane\nmarker\n\t\n";
    let mixes = read(text);
    assert_eq!(mixes.len(), 1);
    let m = &mixes[0];
    assert!(m.tempo.iter().all(|p| p.bar.is_finite() && (20.0..=999.0).contains(&p.value)));
    for c in &m.lanes[0].clips {
        match c {
            Clip::Song(s) => {
                assert!(s.at.is_finite() && s.at >= 0.0 && s.loops >= 1);
                match s.span {
                    Span::Seconds(a, b) => assert!(b >= a + 1.0),
                    Span::Bars(a, b) => assert!(b > a),
                }
            }
            Clip::Effect(e) => assert!(e.at.is_finite() && e.bars >= 0.25 && e.beats > 0.0),
            Clip::Sample(p) => assert!(p.at >= 0.0 && p.every.is_finite() && p.times >= 1),
        }
    }
    let end = m.seconds(64.0);
    assert!(end.is_finite() && m.bar_at(end).is_finite());
}
