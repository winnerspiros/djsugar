use std::path::Path;

use djsugar_engine::AVAILABLE_EFFECTS;
use djsugar_engine::songmap::RATE;

use super::super::check::Songs;
use super::super::live::{self, Do, Player};
use super::super::*;
use super::{Fake, beat, dir, made, pop, rendered, rms};

fn unit(name: &str) -> Effect {
    Effect::Unit(AVAILABLE_EFFECTS.iter().position(|e| *e == name).unwrap() as u8)
}

fn p(bar: f64, value: f32) -> Point {
    Point { bar, value, shape: Shape::Line }
}

/// A mix of every part a project holds.
fn full() -> Mix {
    let mut m = Mix::new("Full", 124.0);
    let mut c = SongClip::new("/m/a.flac", "A", "Song", Span::Bars(0, 32), 0.0);
    c.auto_mut(Control::Volume).extend([p(0.0, 1.0), p(8.0, 0.4)]);
    c.auto_mut(Control::Kill(0)).push(Point { bar: 4.0, value: 1.0, shape: Shape::Step });
    c.auto_mut(Control::Stem(3)).push(p(2.0, 0.0));
    c.auto_mut(Control::Pitch).push(p(0.0, -1.0));
    c.act(4.0, Play::Jump { to: 12.5, cue: Some(2) });
    c.act(8.0, Play::Loop { beats: 2.0, bars: 2.0 });
    c.act(12.0, Play::Roll { beats: 0.25, bars: 0.5 });
    c.act(14.0, Play::Scratch { bars: 1.0 });
    c.act(20.0, Play::Backspin { bars: 1.0 });
    c.act(24.0, Play::Jump { to: 0.0, cue: None });
    c.act(28.0, Play::Brake { bars: 2.0 });
    let mut e = EffectClip::new(unit("Reverb"), 2.0, 4.0);
    e.params = vec![vec![p(0.0, 0.2), p(4.0, 0.9)], Vec::new(), vec![p(0.0, 0.7)]];
    e.bands = [vec![p(0.0, 0.0)], Vec::new(), vec![p(0.0, 1.0)]];
    m.lanes.push(Lane { name: "A".into(), clips: vec![Clip::Song(c), Clip::Effect(e)], ..Lane::default() });
    m.lanes.push(Lane { name: "B".into(), ..Lane::default() });
    m.crossfader = vec![p(0.0, -1.0), p(16.0, 1.0)];
    m.sides = vec![Side::A, Side::B];
    m.hooks = vec![
        Hook { bar: 16.0, cue: Cue::Lights, name: "strobe".into() },
        Hook { bar: 32.0, cue: Cue::Video, name: "loop 3".into() },
    ];
    m.master.push(EffectClip::new(unit("Flanger"), 8.0, 2.0));
    m
}

#[test]
fn every_dj_move_survives_the_round_trip_as_text() {
    let m = full();
    let text = write(std::slice::from_ref(&m));
    assert_eq!(version(&text), Some(VERSION));
    assert_eq!(read(&text), vec![m]);
}

#[test]
fn a_version_one_file_opens_with_the_new_parts_empty() {
    let v1 = "djsugar-mixes 1\nmix\tOld\t\t44100\t0:120:s\t1\nlane\tA\t0\t0\n\
              song\t/a.mp3\tX\tY\tb0-16\t0\t15\t0\t0:e\t0:e\t110\t0\t1\t\t\t\t\nfx\techo\t4\t1\t0:1:s\t0.75\t0.6\n";
    let back = read(v1);
    assert_eq!(back.len(), 1);
    let Clip::Song(s) = &back[0].lanes[0].clips[0] else { panic!() };
    assert!(s.autos.is_empty() && s.actions.is_empty());
    let Clip::Effect(e) = &back[0].lanes[0].clips[1] else { panic!() };
    assert!(e.params.is_empty() && e.bands.iter().all(Vec::is_empty));
    assert!(back[0].crossfader.is_empty() && back[0].hooks.is_empty() && back[0].side(0) == Side::Thru);
    let again = read(&write(&back));
    assert_eq!(again, back, "a version one mix saves as version two and back unchanged");
}

#[test]
fn a_project_file_opens_and_says_when_a_newer_app_made_it() {
    let d = dir("project");
    let path = d.join(format!("night.{PROJECT}"));
    save_project(&full(), &path).unwrap();
    let (m, note) = open_project(&path).unwrap();
    assert_eq!((m, note), (full(), None));
    let newer = write(&[full()]).replacen("djsugar-mixes 2", "djsugar-mixes 9", 1) + "laser\t1\n";
    std::fs::write(&path, newer).unwrap();
    let (m, note) = open_project(&path).unwrap();
    assert_eq!(m, full());
    assert!(note.unwrap().contains("newer"));
    let _ = std::fs::remove_dir_all(d);
}

fn two_songs(d: &Path, songs: &mut Fake) -> Mix {
    let a = made(d, "pop", &pop(), songs);
    let b = made(d, "beat", &beat(), songs);
    let mut mix = Mix::new("Live", 120.0);
    mix.rate = RATE;
    let mut ca = SongClip::new(&a.song.path, "A", "Pop", Span::Bars(0, 16), 0.0);
    ca.fade_out = Fade { bars: 4.0, shape: FadeShape::Equal };
    ca.act(6.0, Play::Roll { beats: 0.5, bars: 1.0 });
    let mut cb = SongClip::new(&b.song.path, "B", "Beat", Span::Bars(0, 16), 12.0);
    cb.shift = 1;
    let echo = EffectClip { amount: vec![p(0.0, 0.8)], ..EffectClip::new(unit("Echo"), 14.0, 2.0) };
    mix.lanes = vec![
        Lane { clips: vec![Clip::Song(ca)], ..Lane::default() },
        Lane { clips: vec![Clip::Song(cb), Clip::Effect(echo)], ..Lane::default() },
    ];
    mix.master.push(Move::FilterSweep.clip(20.0, 4.0));
    mix
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn live_playback_in_any_callback_size_is_the_export_sample_for_sample() {
    let d = dir("player");
    let mut songs = Fake::default();
    let mix = two_songs(&d, &mut songs);
    let want = rendered(&mix, &songs, 0.0, 28.0);
    let mut player = Player::new(&mix, &songs, 0.0);
    let mut got = Vec::new();
    let sizes = [1usize, 64, 997, 128, 4096, 31, 480];
    let mut k = 0;
    while got.len() < want.len() {
        let mut buf = vec![[0f32; 2]; sizes[k % sizes.len()].min(want.len() - got.len())];
        player.fill(&mut buf);
        got.extend_from_slice(&buf);
        k += 1;
    }
    assert!(got == want, "the live stream is not the render");
    assert!((player.bar() - 28.0).abs() < 1e-3, "{}", player.bar());
    let _ = std::fs::remove_dir_all(d);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_unit_effect_plays_through_the_decks_own_rack_the_same_every_time() {
    let d = dir("unit");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("u", 120.0);
    mix.rate = RATE;
    let dry = vec![Clip::Song(SongClip::new(&a.song.path, "", "", Span::Bars(8, 16), 0.0))];
    mix.lanes = vec![Lane { clips: dry.clone(), ..Lane::default() }];
    let plain = rendered(&mix, &songs, 0.0, 8.0);
    let mut wet = dry;
    let mut e = EffectClip { amount: vec![p(0.0, 1.0)], ..EffectClip::new(unit("Bitcrusher"), 2.0, 4.0) };
    e.params = vec![vec![p(0.0, 1.0)]];
    wet.push(Clip::Effect(e));
    mix.lanes = vec![Lane { clips: wet, ..Lane::default() }];
    let one = rendered(&mix, &songs, 0.0, 8.0);
    let two = rendered(&mix, &songs, 0.0, 8.0);
    let bar = mix.frame(1.0) as usize;
    assert!(one == two, "the same project renders the same twice");
    assert!(one[..2 * bar] == plain[..2 * bar], "nothing changes before the effect");
    let diff: f32 = one[3 * bar..5 * bar].iter().zip(&plain[3 * bar..5 * bar]).map(|(a, b)| (a[0] - b[0]).abs()).sum();
    assert!(diff / (2 * bar) as f32 > 1e-3, "the effect is heard: {diff}");
    let _ = std::fs::remove_dir_all(d);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_jump_plays_the_song_from_its_new_second_and_a_brake_ends_in_silence() {
    let d = dir("jump");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("j", 120.0);
    mix.rate = RATE;
    let mut c = SongClip::new(&a.song.path, "", "", Span::Bars(0, 16), 0.0);
    c.act(2.0, Play::Jump { to: 40.0, cue: None });
    c.act(6.0, Play::Brake { bars: 1.0 });
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    let out = rendered(&mix, &songs, 0.0, 10.0);
    let src = sugar_decode::file(Path::new(&a.song.path)).unwrap();
    let bar = mix.frame(1.0) as usize;
    let from = (check::bar_start(&songs.map(&a.song.path).unwrap(), 0) * f64::from(RATE)).round() as usize;
    assert!(out[..2 * bar] == src.frames[from..from + 2 * bar], "the song plays as it is up to the jump");
    let to = (40.0 * f64::from(RATE)) as usize;
    let close =
        out[2 * bar..6 * bar].iter().zip(&src.frames[to..to + 4 * bar]).all(|(a, b)| (a[0] - b[0]).abs() < 1e-4);
    assert!(close, "after the jump it plays from second 40");
    assert!(rms(&out[7 * bar..]) < 1e-6, "silent once the brake has stopped it");
    let _ = std::fs::remove_dir_all(d);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_fader_kills_and_crossfader_quiet_what_they_should() {
    let d = dir("fader");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let mut mix = Mix::new("f", 120.0);
    mix.rate = RATE;
    let mut c = SongClip::new(&a.song.path, "", "", Span::Bars(8, 16), 0.0);
    c.auto_mut(Control::Volume).extend([
        Point { bar: 0.0, value: 1.0, shape: Shape::Step },
        Point { bar: 2.0, value: 0.0, shape: Shape::Step },
    ]);
    let mut k = SongClip::new(&a.song.path, "", "", Span::Bars(8, 16), 0.0);
    for b in 0..3 {
        k.auto_mut(Control::Kill(b)).push(Point { bar: 4.0, value: 1.0, shape: Shape::Step });
        k.auto_mut(Control::Kill(b)).insert(0, Point { bar: 0.0, value: 0.0, shape: Shape::Step });
    }
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    let out = rendered(&mix, &songs, 0.0, 8.0);
    let bar = mix.frame(1.0) as usize;
    assert!(rms(&out[..2 * bar]) > 0.01 && rms(&out[2 * bar..]) == 0.0, "the fader down is silence");
    mix.lanes = vec![Lane { clips: vec![Clip::Song(k)], ..Lane::default() }];
    let out = rendered(&mix, &songs, 0.0, 8.0);
    assert!(rms(&out[..4 * bar]) > 0.01 && rms(&out[5 * bar..]) < 1e-3, "every band killed is all but silence");
    let c = SongClip::new(&a.song.path, "", "", Span::Bars(8, 16), 0.0);
    mix.lanes = vec![Lane { clips: vec![Clip::Song(c)], ..Lane::default() }];
    mix.sides = vec![Side::A];
    mix.crossfader =
        vec![Point { bar: 0.0, value: -1.0, shape: Shape::Step }, Point { bar: 4.0, value: 1.0, shape: Shape::Step }];
    let out = rendered(&mix, &songs, 0.0, 8.0);
    assert!(rms(&out[..4 * bar]) > 0.01 && rms(&out[4 * bar + 1024..]) < 1e-6, "side A is gone with the fader at B");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_plan_lays_overlapping_songs_on_two_decks_and_a_hand_takes_one_over() {
    let d = dir("plan");
    let mut songs = Fake::default();
    let mix = two_songs(&d, &mut songs);
    let (steps, left) = live::plan(&mix, &songs);
    assert!(left.is_empty(), "{left:?}");
    let loads: Vec<_> = steps.iter().filter(|s| matches!(s.what, Do::Load { .. })).map(|s| (s.bar, s.deck)).collect();
    assert_eq!(loads, vec![(0.0, Some(0)), (11.0, Some(1))], "each song loads a bar ahead on a deck of its own");
    assert!(steps.windows(2).all(|w| w[0].bar <= w[1].bar), "in bar order");
    let lane = |item: &str, deck| {
        steps.iter().any(|s| s.deck == deck && matches!(&s.what, Do::Lane { item: i, .. } if i == item))
    };
    assert!(lane("volume", Some(0)), "the fade rides deck 1's fader");
    assert!(lane("meta", Some(1)), "the echo rides deck 2's unit");
    assert!(lane("meta", None), "the master sweep rides the beat effects unit");
    let rolls =
        steps.iter().filter(|s| matches!(&s.what, Do::Set { item, .. } if item == "beatlooproll_activate")).count();
    assert_eq!(rolls, 2, "a roll is held and let go");
    let all = steps.iter().all(|s| match &s.what {
        Do::Lane { points, .. } => points.len() <= djsugar_engine::automation::MAX_POINTS,
        _ => true,
    });
    assert!(all, "no lane holds more points than the engine takes");
    let taken = live::take_over(&steps, Some(0), 13.0);
    assert!(taken.iter().any(|(g, i)| g == "[Channel1]" && i == "volume"), "{taken:?}");
    let rest = live::without(&steps, 0, 13.0);
    assert!(rest.iter().all(|s| s.deck != Some(0) && s.bar >= 13.0) && rest.iter().any(|s| s.deck == Some(1)));
    let _ = std::fs::remove_dir_all(d);
}

#[cfg_attr(miri, ignore = "files and seconds of sound, interpreted")]
#[test]
fn a_bundle_brings_its_audio_and_maps_to_another_place() {
    let d = dir("bundle");
    let mut songs = Fake::default();
    let mut mix = two_songs(&d, &mut songs);
    mix.lanes[0].clips.push(Clip::Song(SongClip::new("stream:abc", "C", "Streamed", Span::Bars(0, 4), 30.0)));
    let path = d.join(format!("night.{}", bundle::BUNDLE));
    let size = bundle::write(&mix, &songs, &path).unwrap();
    assert!(size > 2 * 22_050 * 4 * 30, "the audio went in: {size} bytes");
    let other = d.join("other");
    let o = bundle::read(&path, &other).unwrap();
    assert_eq!(o.missing, vec!["stream:abc".to_string()]);
    assert_eq!(o.maps.len(), 2);
    let paths: Vec<String> = o
        .mix
        .lanes
        .iter()
        .flat_map(|l| &l.clips)
        .filter_map(|c| if let Clip::Song(s) = c { Some(s.path.clone()) } else { None })
        .collect();
    let local: Vec<_> = paths.iter().filter(|p| !p.starts_with("stream:")).collect();
    assert_eq!(local.len(), 2);
    assert!(local.iter().all(|p| p.starts_with(&*other.to_string_lossy()) && Path::new(p).is_file()), "{paths:?}");
    let mut moved = Fake::default();
    for (p, m) in &o.maps {
        moved.maps.insert(p.to_string_lossy().to_string(), std::sync::Arc::new(m.clone()));
    }
    let mut here = mix.clone();
    here.lanes[0].clips.pop();
    let mut there = o.mix.clone();
    there.lanes[0].clips.pop();
    assert!(
        rendered(&here, &songs, 0.0, 28.0) == rendered(&there, &moved, 0.0, 28.0),
        "it renders the same where it lands"
    );
    std::fs::write(&path, b"PK not a zip").unwrap();
    assert!(bundle::read(&path, &other).is_err());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_zip_checksum_is_the_standard_one() {
    assert_eq!(bundle::crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn a_cue_sheet_and_a_playlist_open_as_a_mix_and_a_set() {
    let d = dir("import");
    let sheet = "PERFORMER \"DJ\"\nTITLE \"Friday\"\nFILE \"mix.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    PERFORMER \"A\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    PERFORMER \"B\"\n    INDEX 01 02:00:00\n  TRACK 03 AUDIO\n    TITLE \"Three\"\n    PERFORMER \"C\"\n    INDEX 01 05:30:37\n";
    let m = import::cue_sheet(sheet, &d, 120.0);
    assert_eq!(m.name, "Friday");
    let clips: Vec<_> = m.lanes[0]
        .clips
        .iter()
        .filter_map(|c| if let Clip::Song(s) = c { Some((s.title.clone(), s.span, s.at)) } else { None })
        .collect();
    assert_eq!(clips[0], ("One".into(), Span::Seconds(0.0, 120.0), 0.0));
    assert_eq!(clips[1].0, "Two");
    assert!((clips[1].2 - 60.0).abs() < 1e-6, "two minutes in at 120 is bar 60: {}", clips[1].2);
    assert_eq!(m.markers[2].text, "C - Three");
    let list = d.join("list.m3u");
    std::fs::write(&list, "#EXTM3U\n#EXTINF:200,A - One\none.mp3\n#EXTINF:180,B - Two\nsub/two.flac\n").unwrap();
    let sets = import::sets(&list).unwrap();
    let titles: Vec<_> = sets[0].songs.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two"]);
    assert!(sets[0].songs[1].path.ends_with("two.flac"));
    let _ = std::fs::remove_dir_all(d);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn checks_name_a_missing_file_and_an_overlap_too_long() {
    let d = dir("checks");
    let mut songs = Fake::default();
    let a = made(&d, "pop", &pop(), &mut songs);
    let b = made(&d, "beat", &beat(), &mut songs);
    let mut mix = Mix::new("c", 120.0);
    mix.lanes = vec![
        Lane {
            clips: vec![Clip::Song(SongClip::new(&a.song.path, "", "Pop", Span::Bars(0, 48), 0.0))],
            ..Lane::default()
        },
        Lane {
            clips: vec![Clip::Song(SongClip::new(&b.song.path, "", "Beat", Span::Bars(0, 48), 4.0))],
            ..Lane::default()
        },
    ];
    let flags = check::check(&mix, &songs);
    assert!(flags.iter().any(|f| f.what.contains("play over each other for 44 bars")), "{flags:?}");
    std::fs::remove_file(&b.song.path).unwrap();
    let flags = check::check(&mix, &songs);
    assert!(flags.iter().any(|f| f.what.contains("Beat's file is missing")), "{flags:?}");
    let _ = std::fs::remove_dir_all(d);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_mix_exports_as_opus_and_mp3_marked_with_its_songs_and_its_set_as_m3u8() {
    let d = dir("opus");
    let mut songs = Fake::default();
    let mix = two_songs(&d, &mut songs);
    let mut o = export::Options::new(d.join("out"));
    for (format, kind) in [(export::Format::Opus(160), "OPUS"), (export::Format::Mp3(320), "MP3")] {
        (o.format, o.cover) = (format, false);
        let made = export::export(&mix, &songs, &o, &export::Job::default()).unwrap();
        assert_eq!(made[0].extension().unwrap(), format.extension());
        let back = sugar_decode::file(&made[0]).unwrap();
        assert_eq!(back.rate, format.rate(mix.rate));
        let got = back.frames.len() as f64 / f64::from(back.rate);
        assert!((56.0..60.0).contains(&got), "{got} s for a mix of 28 bars at 120 and an echo's tail");
        assert!(rms(&back.frames) > 0.01);
        assert!(std::fs::read_to_string(made[0].with_extension("cue")).unwrap().contains(&format!("\" {kind}\n")));
        let tags = djsugar_engine::tags::read(&made[0]).unwrap();
        assert_eq!(tags.title, mix.name, "{}", format.label());
    }
    let list = export::m3u8(&mix, &songs);
    let set = crate::prepare::set::from_m3u8(&list);
    let titles: Vec<_> = set.songs.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Pop", "Beat"]);
    assert!(list.contains("#EXTINF:32,A - Pop"), "{list}");
    let _ = std::fs::remove_dir_all(d);
}
