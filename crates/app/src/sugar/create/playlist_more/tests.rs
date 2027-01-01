//! The clip lists' actions by touch and keys, and the song view held to its promises on songs made by chance.

use super::super::tests::{paint_at, tap};
use super::chords::{CHORD_KEY, chord_of, triad_of, voiced};
use super::*;
use crate::create::Marker;
use crate::create::arrange::{self, section_name};

const DESK: (f32, f32) = (1600.0, 1000.0);
const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, meta: false };
const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, meta: false };
const ALT: Mods = Mods { ctrl: false, shift: false, alt: true, meta: false };
const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, meta: false };

fn song(clips: Vec<Clip>) -> State {
    let mut s = State::new(None, |_| None, None, 48_000);
    s.view = View::Create;
    s.create.section = SONG;
    s.create.project.clips = clips;
    paint_at(&mut s, DESK.0, DESK.1);
    s
}

/// The row that does `m` picked by touch from the list `menu`, which holds it.
fn pick(s: &mut State, menu: Menu, m: Mo) {
    s.create.open_menu(menu, (300.0, 200.0));
    paint_at(s, DESK.0, DESK.1);
    let act = Cr::Song(Sg::More(m));
    let n = s.create.list.rows.iter().position(|r| r.act == act).unwrap_or_else(|| panic!("{m:?} is in {menu:?}"));
    tap(s, Cr::Song(Sg::Row(n as u16)));
    paint_at(s, DESK.0, DESK.1);
}

fn places(s: &State) -> Vec<(usize, u32, u32)> {
    let mut v: Vec<_> = s.create.project.clips.iter().map(|c| (c.track, c.at_ticks(), c.len_ticks())).collect();
    v.sort_unstable();
    v
}

fn pattern(track: usize, at: u32, len: u32) -> Clip {
    Clip::new(track, at, len, Kind::Pattern(0))
}

#[test]
fn a_clip_is_chopped_on_bars_beats_and_the_snap_and_its_pieces_play_on() {
    let mut s = song(vec![pattern(0, 8, 40), pattern(1, 0, 16)]);
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
    assert_eq!(places(&s), [(0, 192, 192), (0, 384, 384), (0, 768, 384), (1, 0, 384)], "cut at bars 2 and 3");
    let offsets: Vec<u32> = s.create.project.clips.iter().filter(|c| c.track == 0).map(Clip::offset_ticks).collect();
    assert_eq!(offsets.iter().copied().max(), Some(576), "each piece plays on from where it was cut");
    assert_eq!(s.create.chosen_clips().len(), 3, "the pieces are chosen, for the next thing done to them");
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(places(&s), [(0, 192, 960), (1, 0, 384)], "one step back for the whole chop");

    // A bar of three beats from step 16: beats and bars follow the metre.
    s.create.project.metre = vec![(16, (3, 4))];
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
    let starts: Vec<u32> = places(&s).iter().filter(|c| c.0 == 0).map(|c| c.1 / STEP).collect();
    assert_eq!(starts, [8, 16, 28, 40], "bars of three beats after the change");
    s.create_key(Key::Char('z'), CTRL);
    s.create.choose(vec![1], Some(1));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Beat));
    assert_eq!(places(&s).iter().filter(|c| c.0 == 1).count(), 4, "a bar of four is four beats");

    // The song's markers, where it has any.
    assert!(!s.create.more_rows(&s, Page::Chop).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Chop(Grid::Marks)))));
    s.create.project.markers =
        [0, 12, 30, 48].iter().map(|&at| crate::create::Marker { at, name: "Part".into() }).collect();
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Marks));
    let starts: Vec<u32> = places(&s).iter().filter(|c| c.0 == 0).map(|c| c.1 / STEP).collect();
    assert_eq!(starts, [8, 12, 30], "a piece a section; the markers at its ends cut nothing");
    s.create_key(Key::Char('z'), CTRL);

    // The loop region's two ends: what is inside it becomes a clip of its own.
    s.create.project.looped = Some((12, 20));
    s.create.choose(vec![0, 1], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Region));
    let starts: Vec<u32> = places(&s).iter().filter(|c| c.0 == 0).map(|c| c.1 / STEP).collect();
    assert_eq!(starts, [8, 12, 20]);
    assert_eq!(places(&s).iter().filter(|c| c.0 == 1).count(), 4, "a piece neither end crosses is left as it is");
    s.create_key(Key::Char('z'), CTRL);
    s.create.project.looped = None;

    // The snap's own lines, and none when it is off.
    s.create.list.snap = 2;
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Snap));
    assert_eq!(places(&s).iter().filter(|c| c.0 == 0).count(), 5, "half notes over ten beats");
    s.create.list.snap = super::super::playlist::SNAPS_OF_SONG.len() - 1;
    assert!(!s.create.more_rows(&s, Page::Chop).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Chop(Grid::Snap)))));
}

/// The lists of this file as pictures on a landscape phone and a desktop, written where CREATE_SHOTS names.
#[test]
#[ignore = "writes pictures"]
fn more_shots() {
    let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let sizes = [("phone", 2316u32, 1080u32, 2.6f32), ("upright", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)];
    for (tag, w, h, scale) in sizes {
        let pages = [
            ("clip", Menu::Clip),
            ("choose", Menu::More(Page::Choose)),
            ("chop", Menu::More(Page::Chop)),
            ("place", Menu::More(Page::Place)),
            ("patterns", Menu::More(Page::Patterns)),
            ("find", Menu::More(Page::Find)),
            ("chords", Menu::More(Page::Chords)),
            ("sound", Menu::More(Page::Sound)),
        ];
        for (name, menu) in pages {
            let size = (w as f32 / scale, h as f32 / scale);
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.section = SONG;
            s.create.project = crate::create::template(2);
            let audio = Clip::new(1, 16, 32, Kind::Audio("Break.wav".into()));
            s.create.project.clips = vec![pattern(0, 0, 16), audio, pattern(0, 32, 16), pattern(2, 16, 48)];
            for n in ["Verse", "Chorus", "Fill"] {
                let k = s.create.project.add_pattern();
                s.create.project.patterns[k].name = n.into();
            }
            paint_at(&mut s, size.0, size.1);
            let lead = if name == "patterns" { 0 } else { 1 };
            s.create.choose(vec![lead, 2], Some(lead));
            s.create.list.finder.query = "end".into();
            if name == "chords" {
                s.create.project.looped = Some((0, 128));
                s.with_create(|c, s| c.more_do(s, Mo::Chords(0)));
            }
            s.create.open_menu(menu, (size.0 * 0.3, size.1 * 0.25));
            // As it stands once it has faded in.
            s.create.list.menu_since = None;
            paint_at(&mut s, size.0, size.1);
            super::super::tests::shot(&mut s, (w, h, scale), &format!("{dir}/more_{name}_{tag}.ppm"));
        }
    }
}

/// Every action of this file on songs made by chance, with clips chosen by chance: none may leave a clip of no
/// length, choose a clip that is not there, or change the song in more or less than one step of undo.
#[test]
fn whatever_is_done_to_whatever_song_is_one_step_of_undo_and_leaves_it_whole() {
    use structure::{Loop, Section, Take};
    let dir = std::env::temp_dir().join(format!("create-whatever-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let real = dir.join("take.wav");
    // Six seconds with a second of silence in them, read as a song of three sections with a loop.
    let voice = |i: usize| if (16_000..24_000).contains(&i) { 0.0 } else { (i as f32 * 0.3).sin() * 0.4 };
    let flat: Vec<f32> = (0..8_000 * 6).flat_map(|i| [voice(i); 2]).collect();
    std::fs::write(&real, crate::sounds::wav(2, 8_000, &flat)).unwrap();
    let part = |from, to, label| Section {
        from,
        to,
        label,
        confidence: 1.0,
        group: 0,
        energy: 0.5,
        vocal: 0.0,
        edge: None,
        lines: (0, 0),
    };
    let sections = vec![part(0, 1, Label::Intro), part(1, 2, Label::Verse), part(2, 3, Label::Drop)];
    let loops = vec![Loop { from: 1, bars: 1, take: Take::Full, score: 0.9 }];
    let form = Arc::new(Structure { bar: 2.0, first: 0.0, sections, loops, ..Structure::default() });
    let mut s = song(Vec::new());
    s.create.list.waves.get(&real, false);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        s.create.list.waves.collect();
    }
    assert!(s.create.list.waves.peek(&real).is_some(), "the take is read");
    s.create.list.form = Some((real.clone(), Some(form), crate::clock::now()));
    s.create.project.add_pattern();
    s.create.project.add_pattern();
    s.create.project.patterns[1].resize(32);
    let mut dice = Dice(0x5eed_1234_abcd_ef01);
    let mut roll = |n: u64| (dice.next() >> 11) % n;
    let grids = [Grid::Bar, Grid::Beat, Grid::Half, Grid::Step, Grid::Snap, Grid::Marks, Grid::Region, Grid::Sections];
    let orders = [Order::Kept, Order::Back, Order::Mixed];
    let mut decoded = render::Decoded::default();
    let mut changed = 0;
    for round in 0..900 {
        let kind = |k: u64, n: u64| match k {
            0 | 1 => Kind::Pattern(n as usize % 3),
            2 => Kind::Audio(if n % 3 == 0 { "nowhere/b.wav".into() } else { real.clone() }),
            _ => Kind::Automation {
                param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
            },
        };
        let clips: Vec<Clip> = (0..1 + roll(12))
            .map(|_| {
                let mut c = Clip::new(roll(4) as usize, 0, 1, kind(roll(4), roll(8)));
                c.set_ticks(roll(96 * 24) as u32, 1 + roll(48 * 24) as u32, roll(8 * 24) as u32);
                (c.group, c.mute, c.fit, c.reverse) = (roll(3) as u32, roll(4) == 0, roll(3) == 0, roll(5) == 0);
                c.fades = (roll(3) as u32, roll(3) as u32);
                c
            })
            .collect();
        let p = &mut s.create.project;
        p.clips = clips;
        p.tracks.clear();
        p.track_mut(1).fixed = roll(4) == 0;
        p.looped = (roll(2) == 0).then(|| (roll(40) as u32, 40 + roll(80) as u32));
        p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 24 * k as u32, name: "Part".into() }).collect();
        p.metre = if roll(3) == 0 { vec![(32, (3, 4))] } else { Vec::new() };
        s.create.history = crate::create::History::default();
        (s.create.cursor, s.create.list.snap) = (roll(120) as u32, roll(8) as usize);
        s.create.picked = (roll(2) == 0).then(|| ("B".into(), "nowhere/b.wav".into()));
        let all = s.create.project.clips.len();
        let chosen: Vec<usize> = (0..all).filter(|_| roll(2) == 0).collect();
        let lead = chosen.first().copied();
        s.create.choose(chosen, lead);
        let m = match roll(31) {
            0 => Mo::Alike,
            1 => Mo::Muted,
            2 => Mo::Others,
            3 => Mo::After,
            4 => Mo::Source(roll(7) as u16),
            5..=7 => Mo::Chop(grids[roll(grids.len() as u64) as usize]),
            8 => Mo::Stutter(grids[roll(4) as usize]),
            9 => Mo::Join,
            10 => Mo::Strip,
            11 => Mo::Snap(roll(2) == 0),
            12 => Mo::Here,
            13 => Mo::Whole,
            14 => Mo::Row(orders[roll(3) as usize]),
            15 => Mo::Fill,
            16 => Mo::Play(roll(4) as u16),
            17 => Mo::Sound,
            18 => Mo::Level,
            19 => Mo::Marks,
            20 => Mo::Loop(roll(3) as u8),
            21 => Mo::Bars(1 << roll(5)),
            22 => Mo::Chop(Grid::Sections),
            23 => Mo::Strip,
            24 => [Mo::Loop(0), Mo::OnBar, Mo::Lead][roll(3) as usize],
            25 => Mo::Follow,
            26 => Mo::Only,
            27 => Mo::Unmute,
            28 => Mo::Chords(roll(6) as u8),
            29 => [Mo::PlayChords, Mo::PlayBass, Mo::NoChords, Mo::HearChords][roll(4) as usize],
            _ => Mo::Close,
        };
        let before = s.create.project.clone();
        s.with_create(|c, s| c.more_do(s, m));
        let after = s.create.project.clone();
        let n = after.clips.len();
        let what = format!("round {round}: {m:?}");
        assert!(after.clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
        assert!(s.create.chosen_clips().iter().all(|&i| i < n), "{what} chose a clip that is not there");
        assert!(s.create.chosen_clips().windows(2).all(|w| w[0] < w[1]), "{what} chose a clip twice");
        if after != before {
            changed += 1;
            // And it can still be played: the engine's project is made of it.
            drop(render::to_studio(&after, &render::clips(&after, What::Song), 0, &mut decoded));
            s.create_key(Key::Char('z'), CTRL);
            assert!(s.create.project == before, "{what}: one undo did not bring the song back");
            s.create_key(Key::Char('y'), CTRL);
            assert!(s.create.project == after, "{what}: redo did not do it again");
        } else {
            s.create_key(Key::Char('z'), CTRL);
            assert!(s.create.project == before, "{what} changed nothing but kept a step of undo");
        }
    }
    assert!(changed > 250, "only {changed} of the rounds did anything: the dice are not trying much");
    let _ = std::fs::remove_dir_all(dir);
}

/// The same for what the song's own lists do to clips, tracks, markers and time: whatever changes the song is
/// one step of undo, and nothing is left chosen that is not there.
#[test]
fn the_songs_own_lists_keep_to_one_step_of_undo_on_songs_made_by_chance() {
    use super::super::playlist::Mk;
    let mut s = song(Vec::new());
    s.create.project.add_pattern();
    s.create.project.add_pattern();
    s.create.list.matching = false;
    let mut dice = Dice(0x0dd5_eed5_7777_0001);
    let mut roll = |n: u64| (dice.next() >> 11) % n;
    let (mut changed, mut idle) = (0, Vec::new());
    let mut decoded = render::Decoded::default();
    for round in 0..1500 {
        let kind = |k: u64, n: u64| match k {
            0 | 1 => Kind::Pattern(n as usize % 3),
            2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
            _ => Kind::Automation {
                param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
            },
        };
        let clips: Vec<Clip> = (0..roll(12))
            .map(|_| {
                let mut c = Clip::new(roll(5) as usize, 0, 1, kind(roll(4), roll(8)));
                c.set_ticks(roll(96 * 24) as u32, 1 + roll(48 * 24) as u32, roll(8 * 24) as u32);
                (c.group, c.mute, c.fit, c.tempo) =
                    (roll(3) as u32, roll(4) == 0, roll(3) == 0, [0.0, 87.0][roll(2) as usize]);
                c.fades = (roll(3) as u32, roll(3) as u32);
                c
            })
            .collect();
        let p = &mut s.create.project;
        p.clips = clips;
        p.tracks.clear();
        for t in 0..roll(5) as usize {
            let track = p.track_mut(t);
            (track.fixed, track.under, track.folded) = (roll(5) == 0, t > 0 && roll(3) == 0, roll(4) == 0);
        }
        p.looped = (roll(2) == 0).then(|| (roll(40) as u32, 40 + roll(80) as u32));
        p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 24 * k as u32, name: "Part".into() }).collect();
        p.metre = if roll(3) == 0 { vec![(32, (3, 4))] } else { Vec::new() };
        p.tempo = if roll(3) == 0 { vec![(16, 140.0)] } else { Vec::new() };
        s.create.history = crate::create::History::default();
        (s.create.cursor, s.create.list.snap) = (roll(120) as u32, roll(8) as usize);
        let all = s.create.project.clips.len();
        let chosen: Vec<usize> = (0..all).filter(|_| roll(2) == 0).collect();
        let lead = chosen.first().copied();
        s.create.choose(chosen, lead);
        s.create.list.copied = s.create.project.clips.iter().take(roll(3) as usize).cloned().collect();
        let n = roll(6) as u16;
        let g = match roll(49) {
            0 => Sg::Clip(Ct::All),
            1 => Sg::Clip(Ct::Cut),
            2 => Sg::Clip(Ct::Copy),
            3 | 4 => Sg::Clip(Ct::Paste),
            5 | 6 => Sg::Clip(Ct::Double),
            7 => Sg::Clip(Ct::Delete),
            8 => Sg::Clip(Ct::Mute),
            9 => Sg::Clip(Ct::Group),
            10 | 11 => Sg::Clip(Ct::Split),
            12 | 13 => Sg::Clip(Ct::SplitHere),
            14 => Sg::Clip(Ct::Unique),
            15 | 16 => Sg::Clip(Ct::Merge),
            17 | 18 => Sg::Clip(Ct::Parts),
            19 => Sg::Clip(Ct::Reverse),
            20 => Sg::Clip(Ct::Fit),
            21 => Sg::Clip(Ct::Halve),
            22 => Sg::Clip(Ct::Twice),
            23 => Sg::Clip(Ct::Curve(roll(4) as u8)),
            24 => Sg::Clip(Ct::Colour(roll(9) as u8)),
            25 => Sg::Clip(Ct::Plain),
            26 => Sg::Track(n, Tr::Mute),
            27 => Sg::Track(n, Tr::Solo),
            28 => Sg::Track(n, Tr::Colour(roll(9) as u8)),
            29 => Sg::Track(n, Tr::Choose),
            30 | 31 => Sg::Track(n, Tr::Insert),
            32 | 33 => Sg::Track(n, Tr::Clone),
            34 | 35 => Sg::Track(n, Tr::Remove),
            36 => Sg::Track(n, Tr::Up),
            37 => Sg::Track(n, Tr::Down),
            38 => Sg::Track(n, Tr::Size(50 + roll(200) as u8)),
            39 => Sg::Track(n, [Tr::Lock, Tr::Content, Tr::Under, Tr::Fold][roll(4) as usize]),
            40 => Sg::Marker(n % 4, [Mk::Loop, Mk::Double, Mk::Earlier, Mk::Later][roll(4) as usize]),
            41 => Sg::Marker(n % 4, [Mk::Mute, Mk::Tempo, Mk::Metre, Mk::Cut][roll(4) as usize]),
            42 => Sg::Marker(n % 4, Mk::Remove),
            43 | 44 => Sg::Time(Tm::Insert),
            45 | 46 => Sg::Time(Tm::Delete),
            47 => Sg::Time(Tm::Double),
            _ => Sg::Time(Tm::Choose),
        };
        let before = s.create.project.clone();
        s.with_create(|c, s| c.song_do(s, g));
        let after = s.create.project.clone();
        let what = format!("round {round}: {g:?}");
        assert!(after.clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
        assert!(
            s.create.chosen_clips().iter().all(|&i| i < after.clips.len()),
            "{what} chose a clip that is not there"
        );
        s.create_key(Key::Char('z'), CTRL);
        if after != before {
            changed += 1;
            drop(render::to_studio(&after, &render::clips(&after, What::Song), 0, &mut decoded));
            assert!(s.create.project == before, "{what}: one undo did not bring the song back");
            s.create_key(Key::Char('y'), CTRL);
            assert!(s.create.project == after, "{what}: redo did not do it again");
        } else if s.create.project != before {
            idle.push(what);
        }
    }
    assert!(changed > 400, "only {changed} of the rounds did anything");
    assert!(idle.is_empty(), "undo after these changed a song they had left alone: {idle:?}");
}

/// A finger put down anywhere on songs made by chance, with any tool, moved about and lifted: the song is whole
/// after it, and as it was or one undo from that.
#[test]
fn a_finger_doing_anything_on_the_song_leaves_it_whole_and_one_undo_from_where_it_was() {
    use super::super::playlist::TOOLS_OF_SONG;
    let mut s = song(Vec::new());
    s.create.project.add_pattern();
    s.create.project.add_pattern();
    s.create.list.matching = false;
    let mut dice = Dice(0xf1e2_d3c4_b5a6_9788);
    let mut roll = |n: u64| (dice.next() >> 11) % n.max(1);
    let mut decoded = render::Decoded::default();
    let mut changed = 0;
    for round in 0..300 {
        let kind = |k: u64, n: u64| match k {
            0 | 1 => Kind::Pattern(n as usize % 3),
            2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
            _ => Kind::Automation {
                param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
            },
        };
        let clips: Vec<Clip> = (0..roll(14))
            .map(|_| {
                let mut c = Clip::new(roll(5) as usize, roll(40) as u32, 1 + roll(24) as u32, kind(roll(4), roll(8)));
                (c.group, c.mute, c.fades) = (roll(3) as u32, roll(5) == 0, (roll(3) as u32, roll(3) as u32));
                c
            })
            .collect();
        let p = &mut s.create.project;
        p.clips = clips;
        p.tracks.clear();
        for t in 0..roll(5) as usize {
            let track = p.track_mut(t);
            (track.fixed, track.under, track.folded) = (roll(6) == 0, t > 0 && roll(4) == 0, roll(5) == 0);
        }
        p.looped = (roll(2) == 0).then(|| (roll(20) as u32, 20 + roll(30) as u32));
        p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 16 * k as u32, name: "Part".into() }).collect();
        p.tempo = if roll(3) == 0 { vec![(16, 140.0)] } else { Vec::new() };
        s.create.history = crate::create::History::default();
        s.create.shut_menu();
        (s.create.naming, s.create.launch, s.create.section) = (None, false, SONG);
        (s.create.list.tool, s.create.list.snap) = (TOOLS_OF_SONG[roll(7) as usize].1, roll(8) as usize);
        (s.create.song_x, s.create.song_px) = (roll(8) as f32, [4.0, 10.0, 24.0][roll(3) as usize]);
        let all = s.create.project.clips.len();
        let chosen: Vec<usize> = (0..all).filter(|_| roll(3) == 0).collect();
        let lead = chosen.first().copied();
        s.create.choose(chosen, lead);
        let (w, h) = if roll(2) == 0 { (915.0, 412.0) } else { DESK };
        paint_at(&mut s, w, h);
        let g = s.create.lanes.r;
        let mut at = (g.x - 80.0 + roll(g.w as u64 + 80) as f32, g.y - 70.0 + roll(g.h as u64 + 70) as f32);
        let before = s.create.project.clone();
        s.pointer_down(1, at.0, at.1);
        for _ in 0..roll(4) {
            at = (at.0 + roll(400) as f32 - 200.0, at.1 + roll(160) as f32 - 80.0);
            s.pointer_move(1, at.0, at.1);
        }
        s.pointer_up(1, at.1);
        paint_at(&mut s, w, h);
        let after = s.create.project.clone();
        let what = format!("round {round}: {:?} from {at:?}", s.create.list.tool);
        assert!(after.clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
        assert!(
            s.create.chosen_clips().iter().all(|&i| i < after.clips.len()),
            "{what} chose a clip that is not there"
        );
        if after != before {
            changed += 1;
            drop(render::to_studio(&after, &render::clips(&after, What::Song), 0, &mut decoded));
            s.create_key(Key::Char('z'), CTRL);
            assert!(s.create.project == before, "{what}: one undo did not bring the song back");
        }
    }
    assert!(changed > 60, "only {changed} of the touches did anything");
}

/// A dozen things done one after another to each of 50 songs made by chance (touches, keys, this file's actions
/// and the song's own): the song stays whole after each, and undo, pressed until nothing is left, brings back
/// the song it began as.
#[test]
fn a_session_of_anything_is_undone_step_by_step_to_the_song_it_began_with() {
    use super::super::playlist::{Mk, TOOLS_OF_SONG};
    const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false, meta: false };
    let mut s = song(Vec::new());
    s.create.project.add_pattern();
    s.create.project.add_pattern();
    s.create.list.matching = false;
    let mut dice = Dice(0xabad_1dea_0f00_d001);
    let mut roll = |n: u64| (dice.next() >> 11) % n.max(1);
    let keys = [
        (Key::Char('a'), CTRL),
        (Key::Char('c'), CTRL),
        (Key::Char('x'), CTRL),
        (Key::Char('v'), CTRL),
        (Key::Char('b'), CTRL),
        (Key::Char('g'), CTRL),
        (Key::Char('g'), CTRL_SHIFT),
        (Key::Char('u'), CTRL),
        (Key::Char('e'), CTRL),
        (Key::Char('z'), CTRL),
        (Key::Char('y'), CTRL),
        (Key::Char('m'), SHIFT),
        (Key::Char('c'), SHIFT),
        (Key::Char('i'), SHIFT),
        (Key::Char('q'), NONE),
        (Key::Char('q'), SHIFT),
        (Key::Delete, NONE),
        (Key::Delete, SHIFT),
        (Key::Left, SHIFT),
        (Key::Right, SHIFT),
        (Key::Up, SHIFT),
        (Key::Down, SHIFT),
        (Key::Left, NONE),
        (Key::Right, NONE),
        (Key::Home, NONE),
        (Key::End, NONE),
        (Key::Escape, NONE),
    ];
    let grids = [Grid::Bar, Grid::Beat, Grid::Half, Grid::Step, Grid::Snap, Grid::Marks, Grid::Region];
    for session in 0..50 {
        let kind = |k: u64, n: u64| match k {
            0 | 1 => Kind::Pattern(n as usize % 3),
            2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
            _ => Kind::Automation {
                param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
            },
        };
        let clips: Vec<Clip> = (0..roll(10))
            .map(|_| {
                let mut c = Clip::new(roll(5) as usize, roll(40) as u32, 1 + roll(24) as u32, kind(roll(4), roll(8)));
                (c.group, c.mute, c.fades) = (roll(3) as u32, roll(5) == 0, (roll(3) as u32, roll(3) as u32));
                c
            })
            .collect();
        let p = &mut s.create.project;
        p.clips = clips;
        p.tracks.clear();
        p.track_mut(roll(4) as usize).fixed = roll(4) == 0;
        p.looped = (roll(2) == 0).then(|| (roll(20) as u32, 20 + roll(30) as u32));
        p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 16 * k as u32, name: "Part".into() }).collect();
        s.create.history = crate::create::History::default();
        s.create.shut_menu();
        (s.create.naming, s.create.launch, s.create.section) = (None, false, SONG);
        (s.create.song_x, s.create.song_px, s.create.cursor) = (0.0, 10.0, roll(60) as u32);
        s.create.choose(Vec::new(), None);
        s.create.list.copied.clear();
        let (w, h) = if roll(2) == 0 { (915.0, 412.0) } else { DESK };
        paint_at(&mut s, w, h);
        let began = s.create.project.clone();
        let mut done = Vec::new();
        for _ in 0..12 {
            let n = roll(6) as u16;
            let op = match roll(10) {
                0..=2 => {
                    s.create.list.tool = TOOLS_OF_SONG[roll(7) as usize].1;
                    let g = s.create.lanes.r;
                    let mut at = (g.x - 80.0 + roll(g.w as u64 + 80) as f32, g.y - 70.0 + roll(g.h as u64 + 70) as f32);
                    s.pointer_down(1, at.0, at.1);
                    for _ in 0..roll(3) {
                        at = (at.0 + roll(300) as f32 - 150.0, at.1 + roll(120) as f32 - 60.0);
                        s.pointer_move(1, at.0, at.1);
                    }
                    s.pointer_up(1, at.1);
                    format!("a touch with {:?} to {at:?}", s.create.list.tool)
                }
                3..=5 => {
                    let (key, mods) = keys[roll(keys.len() as u64) as usize];
                    s.create_key(key, mods);
                    format!("{key:?} {mods:?}")
                }
                6 | 7 => {
                    let m = match roll(12) {
                        0 => Mo::Chop(grids[roll(grids.len() as u64) as usize]),
                        1 => Mo::Stutter(grids[roll(4) as usize]),
                        2 => Mo::Join,
                        3 => Mo::Snap(roll(2) == 0),
                        4 => Mo::Here,
                        5 => Mo::Whole,
                        6 => Mo::Row([Order::Kept, Order::Back, Order::Mixed][roll(3) as usize]),
                        7 => Mo::Fill,
                        8 => Mo::Play(roll(3) as u16),
                        9 => Mo::Close,
                        10 => Mo::Others,
                        _ => [Mo::Source(roll(5) as u16), Mo::Only, Mo::Unmute][roll(3) as usize],
                    };
                    s.with_create(|c, s| c.more_do(s, m));
                    format!("{m:?}")
                }
                _ => {
                    let g = match roll(16) {
                        0 => Sg::Clip(Ct::Paste),
                        1 => Sg::Clip(Ct::Double),
                        2 => Sg::Clip(Ct::Split),
                        3 => Sg::Clip(Ct::SplitHere),
                        4 => Sg::Clip(Ct::Merge),
                        5 => Sg::Clip(Ct::Parts),
                        6 => Sg::Clip(Ct::Unique),
                        7 => Sg::Track(n, Tr::Insert),
                        8 => Sg::Track(n, Tr::Clone),
                        9 => Sg::Track(n, Tr::Remove),
                        10 => Sg::Track(n, [Tr::Up, Tr::Down, Tr::Lock, Tr::Mute][roll(4) as usize]),
                        11 => Sg::Marker(n % 4, [Mk::Double, Mk::Earlier, Mk::Later, Mk::Cut][roll(4) as usize]),
                        12 => Sg::Time(Tm::Insert),
                        13 => Sg::Time(Tm::Delete),
                        14 => Sg::Time(Tm::Double),
                        _ => Sg::Time(Tm::Choose),
                    };
                    s.with_create(|c, s| c.song_do(s, g));
                    format!("{g:?}")
                }
            };
            done.push(op);
            paint_at(&mut s, w, h);
            let clips = &s.create.project.clips;
            let what = format!("session {session}, after {done:?}");
            assert!(clips.iter().all(|c| c.len_ticks() >= 1), "{what}: a clip of no length");
            assert!(
                s.create.chosen_clips().iter().all(|&i| i < clips.len()),
                "{what}: a clip chosen that is not there"
            );
        }
        for _ in 0..40 {
            s.create_key(Key::Char('z'), CTRL);
        }
        assert!(s.create.project == began, "session {session}: undo to the end is not where it began, after {done:?}");
    }
}

/// Everything the finder finds is pressed, on songs made by chance with clips chosen by chance: every row of every
/// list of the song view does something or says why not, and none leaves the song broken.
#[test]
fn every_row_of_every_list_can_be_pressed_on_any_song() {
    use super::super::playlist::{Ar, Mk};
    let mut s = song(Vec::new());
    s.create.project.add_pattern();
    s.create.list.matching = false;
    let mut dice = Dice(0x600d_f00d_cafe_0003);
    let mut roll = |n: u64| (dice.next() >> 11) % n.max(1);
    let (mut pressed, mut names) = (0, std::collections::BTreeSet::new());
    for round in 0..14 {
        let kind = |k: u64, n: u64| match k {
            0 | 1 => Kind::Pattern(n as usize % 2),
            2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
            _ => Kind::Automation {
                param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
            },
        };
        let clips: Vec<Clip> = (0..1 + roll(9))
            .map(|_| {
                let mut c = Clip::new(roll(4) as usize, roll(40) as u32, 1 + roll(24) as u32, kind(roll(4), roll(8)));
                (c.group, c.mute, c.fit) = (roll(3) as u32, roll(5) == 0, roll(3) == 0);
                c
            })
            .collect();
        let markers: Vec<Marker> = (0..roll(3)).map(|k| Marker { at: 16 * k as u32, name: "Am".into() }).collect();
        let (looped, cursor) = ((roll(2) == 0).then(|| (roll(20) as u32, 20 + roll(30) as u32)), roll(60) as u32);
        // The song as each row finds it, the leading clip of every kind in turn.
        let lead = round % clips.len();
        let set = |s: &mut State| {
            let p = &mut s.create.project;
            (p.clips, p.markers, p.looped) = (clips.clone(), markers.clone(), looped);
            p.tracks.clear();
            p.arrangements.truncate(1);
            p.arrangement = 0;
            s.create.history = crate::create::History::default();
            s.create.shut_menu();
            (s.create.naming, s.create.launch, s.create.section, s.create.cursor) = (None, false, SONG, cursor);
            s.create.choose((0..clips.len()).filter(|i| i % 2 == lead % 2).collect(), Some(lead));
        };
        set(&mut s);
        let rows = s.create.found_rows(&s, &[]);
        assert!(rows.len() > 60, "all there is to do: {}", rows.len());
        for r in rows {
            // What starts a thread, writes a file, opens another view or asks for typing has tests of its own.
            let apart = match r.act {
                Cr::Song(Sg::Clip(Ct::Bounce | Ct::Stems | Ct::Rename | Ct::Open)) => true,
                Cr::Song(Sg::Track(_, Tr::Rename) | Sg::Marker(_, Mk::Rename) | Sg::Arr(Ar::Rename)) => true,
                Cr::Song(Sg::More(Mo::Chop(Grid::Hits)) | Sg::Audio) => true,
                Cr::Song(_)
                | Cr::Loop
                | Cr::Mark
                | Cr::Metre
                | Cr::NewArrangement
                | Cr::AutoArrange
                | Cr::NextSection => false,
                _ => true,
            };
            if apart {
                continue;
            }
            set(&mut s);
            s.with_create(|c, s| c.press(s, r.act));
            let clips = &s.create.project.clips;
            let what = format!("round {round}: {}", r.label);
            assert!(clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
            assert!(s.create.chosen_clips().iter().all(|&i| i < clips.len()), "{what} chose a clip that is not there");
            pressed += 1;
            names.insert(r.label);
        }
    }
    assert!(pressed > 900 && names.len() > 110, "{pressed} presses of {} rows", names.len());
}

#[test]
fn deleted_clips_leave_no_gap_and_nothing_lands_on_a_clip_that_lay_under_them() {
    assert_eq!(apart(vec![(10, 20), (20, 30), (50, 60)], &[]), [(10, 30), (50, 60)]);
    assert_eq!(apart(vec![(10, 30), (15, 40)], &[(0, 12), (20, 25), (38, 90)]), [(12, 20), (25, 38)]);
    assert_eq!(apart(vec![(10, 20)], &[(5, 25)]), []);
    let mut s = song(vec![
        pattern(0, 0, 16),
        pattern(0, 16, 16),
        pattern(0, 32, 16),
        pattern(0, 64, 8),
        pattern(1, 0, 16),
        pattern(1, 8, 16),
        pattern(1, 48, 16),
        pattern(2, 40, 16),
    ]);
    // Track 0 loses bars 2 and 3; track 1 a clip that another reaches half under.
    s.create.choose(vec![1, 2, 4], Some(1));
    pick(&mut s, Menu::More(Page::Place), Mo::Close);
    let steps = |s: &State| places(s).iter().map(|c| (c.0, c.1 / STEP, c.2 / STEP)).collect::<Vec<_>>();
    assert_eq!(
        steps(&s),
        [(0, 0, 16), (0, 32, 8), (1, 0, 16), (1, 40, 16), (2, 40, 16)],
        "two bars closed on the first track; half a bar on the second, where a clip lay under the one deleted"
    );
    assert!(s.create.chosen_clips().is_empty());
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips.len(), 8, "one step back");
    s.create.choose(vec![0], Some(0));
    assert!(s.create_key(Key::Delete, SHIFT));
    assert_eq!(steps(&s)[..3], [(0, 0, 16), (0, 16, 16), (0, 48, 8)]);
}

#[test]
fn a_stutter_plays_the_start_of_the_clip_again_on_every_line() {
    let line = Kind::Automation { param: ParamId::new(1, Slot::Strip, STRIP_GAIN), points: Vec::new() };
    let mut sound = Clip::new(0, 6, 10, Kind::Audio("a.wav".into()));
    sound.offset = 5;
    let mut s = song(vec![sound, pattern(1, 0, 8), Clip::new(2, 0, 16, line)]);
    s.create.choose(vec![0, 1, 2], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Stutter(Grid::Beat));
    let heard = |s: &State, t: usize| -> Vec<(u32, u32, u32)> {
        let on = s.create.project.clips.iter().filter(|c| c.track == t);
        let mut v: Vec<_> = on.map(|c| (c.at, c.len, c.offset)).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(heard(&s, 0), [(6, 2, 5), (8, 4, 5), (12, 4, 5)], "each piece from where the clip started");
    assert_eq!(heard(&s, 1), [(0, 4, 0), (4, 4, 0)]);
    assert_eq!(heard(&s, 2), [(0, 16, 0)], "a line has no start to play again: it is left whole");
    assert_eq!(s.create.chosen_clips().len(), 5, "the pieces are chosen");
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips.len(), 3);
    // The loop region goes round all the chosen clips, not only the first.
    s.create.choose(vec![0, 1], Some(0));
    tap(&mut s, Cr::Loop);
    assert_eq!(s.create.project.looped, Some((0, 16)));
    tap(&mut s, Cr::Loop);
    assert_eq!(s.create.project.looped, None, "and off again");
}

#[test]
fn chosen_clips_are_laid_end_to_end_as_they_come_backwards_or_shuffled() {
    let on = |s: &State, t: usize| -> Vec<(u32, u32)> {
        let mut v: Vec<_> = s.create.project.clips.iter().filter(|c| c.track == t).map(|c| (c.at, c.len)).collect();
        v.sort_unstable();
        v
    };
    let mut s = song(vec![pattern(0, 4, 2), pattern(0, 10, 6), pattern(0, 20, 3), pattern(0, 40, 8), pattern(1, 9, 5)]);
    s.create.choose(vec![0, 1, 2, 4], Some(0));
    pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Kept));
    assert_eq!(on(&s, 0), [(4, 2), (6, 6), (12, 3), (40, 8)], "from where the first started; one not chosen stays");
    assert_eq!(on(&s, 1), [(9, 5)], "alone on its track it has nowhere to go");
    pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Back));
    assert_eq!(on(&s, 0), [(4, 3), (7, 6), (13, 2), (40, 8)], "the last first");
    for _ in 0..8 {
        let before = on(&s, 0);
        pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Mixed));
        let now = on(&s, 0);
        assert_ne!(now, before, "another order every time");
        assert!(now[..3].windows(2).all(|w| w[0].0 + w[0].1 == w[1].0) && now[0].0 == 4, "end to end: {now:?}");
        let mut lens: Vec<u32> = now[..3].iter().map(|c| c.1).collect();
        lens.sort_unstable();
        assert_eq!(lens, [2, 3, 6], "the same clips");
    }
    // Already so, nothing is kept for undo.
    s.create.choose(vec![3, 4], Some(3));
    pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Kept));
    s.create.choose(vec![0, 1, 2], Some(0));
    for _ in 0..10 {
        s.create_key(Key::Char('z'), CTRL);
    }
    assert_eq!(on(&s, 0), [(4, 2), (10, 6), (20, 3), (40, 8)], "ten steps back: as it began");
}

#[test]
fn an_action_is_found_by_typing_part_of_its_name_and_done_by_enter_or_a_tap() {
    let mut s = song(vec![pattern(0, 0, 16), pattern(1, 0, 16)]);
    s.create.choose(vec![0], Some(0));
    let labels = |s: &State| s.create.list.rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
    assert!(s.create_key(Key::Char('k'), ALT));
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(s.create.list.menu, Some(Menu::More(Page::Find)));
    assert!(s.create_typing(), "what is typed now goes to the finder");
    assert!(labels(&s).len() > 40, "with nothing typed, all there is to do: {}", labels(&s).len());
    // Enter on no words, with nothing done from here before, does nothing.
    let before = s.create.project.clone();
    s.create.typed_end(true);
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(s.create.project == before && s.create.list.menu.is_none());
    s.create_key(Key::Char('k'), ALT);
    paint_at(&mut s, DESK.0, DESK.1);
    s.create.typed_mut().push_str("stut Half");
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(labels(&s), ["Find: stut Half|", "Chop: Stutter by the half beat"], "every word, in any case");
    // Enter does the first thing found.
    s.create.typed_end(true);
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(s.create.project.clips.iter().filter(|c| c.track == 0).count(), 8, "stuttered by the half beat");
    assert!(s.create.list.menu.is_none() && !s.create_typing());
    s.create_key(Key::Char('z'), CTRL);

    // A tap on a row does that row and no other; the words typed stay until the list shuts.
    s.create.choose(vec![1], Some(1));
    s.create_key(Key::Char('k'), ALT);
    s.create.typed_mut().push_str("mute");
    paint_at(&mut s, DESK.0, DESK.1);
    let rows = labels(&s);
    assert_eq!(rows[0], "Find: mute|", "opened anew, the old words are gone");
    let n = rows.iter().position(|l| l == "Track: Mute").expect("the track's own mute among them");
    assert!(n > 1, "{rows:?}");
    tap(&mut s, Cr::Song(Sg::Row(n as u16)));
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(s.create.project.track(1).mute && !s.create.project.clips[1].mute, "the track, not the clip found first");
    assert!(s.create.list.menu.is_none() && !s.create_typing());

    // With no words, what was done last stands first as "Again", and Enter does it: the track is heard again.
    s.create_key(Key::Char('k'), ALT);
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(labels(&s)[..2], ["Find: |", "Again: Track: Mute"]);
    s.create.typed_end(true);
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(!s.create.project.track(1).mute && s.create.list.menu.is_none());
    // A list too long to spell out is found as a list, and opens.
    s.create.choose(vec![0], Some(0));
    s.create.project.add_pattern();
    s.create_key(Key::Char('k'), ALT);
    s.create.typed_mut().push_str("another pat");
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(labels(&s)[1..], ["Clip: Play another pattern >"]);
    tap(&mut s, Cr::Song(Sg::Row(1)));
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(s.create.list.menu, Some(Menu::More(Page::Patterns)), "the list it names, to pick from");
    s.create.shut_menu();

    // What other programs call a thing finds it too.
    s.create.project.clips.push(Clip::new(2, 0, 16, Kind::Audio("nowhere/a.wav".into())));
    s.create.choose(vec![2], Some(2));
    for (word, found) in [("normalize", "Its sound: Full level"), ("ripple", "Place: Delete and close the gap")] {
        s.create_key(Key::Char('k'), ALT);
        s.create.typed_mut().push_str(word);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(labels(&s)[1..], [found], "{word}");
        s.create.shut_menu();
        paint_at(&mut s, DESK.0, DESK.1);
    }

    // The buttons every view has are found as well: the mixer is two words away.
    s.create_key(Key::Char('k'), ALT);
    s.create.typed_mut().push_str("show mix");
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(labels(&s)[1..], ["Create: Show mixer"]);
    s.create.typed_end(true);
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(s.create.section, MIXER);
    s.create.section = SONG;
    paint_at(&mut s, DESK.0, DESK.1);

    // A touch that only moves the list ends the typing as any touch does; with the list still open it goes on.
    s.create_key(Key::Char('k'), ALT);
    s.create.typed_mut().push_str("mu");
    paint_at(&mut s, DESK.0, DESK.1);
    s.create.typed_end(false);
    assert!(!s.create_typing());
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(s.create_typing() && s.create.typed() == "mu", "the words are there to be typed on");
    s.create.shut_menu();
    paint_at(&mut s, DESK.0, DESK.1);

    // Shut by a touch beside it, nothing is done and typing ends.
    let before = s.create.project.clone();
    s.create_key(Key::Char('k'), ALT);
    s.create.typed_mut().push_str("delete");
    paint_at(&mut s, DESK.0, DESK.1);
    tap(&mut s, Cr::Song(Sg::Shut));
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(s.create.project == before && s.create.list.menu.is_none() && !s.create_typing());
}

#[test]
fn chords_are_written_along_the_song_as_markers_and_played_on_a_channel() {
    assert_eq!(chord_of("Am"), Some((9, &[0, 3, 7][..])));
    assert_eq!(chord_of("Verse F#m7"), Some((6, &[0, 3, 7, 10][..])));
    assert_eq!((chord_of("Bb"), chord_of("Cb")), (Some((10, &[0, 4, 7][..])), Some((11, &[0, 4, 7][..]))));
    assert_eq!((chord_of("Drop"), chord_of("Build"), chord_of("Intro"), chord_of("")), (None, None, None, None));
    assert_eq!((section_name("Verse Am"), section_name("Am"), section_name("Drop")), ("Verse", "", "Drop"));
    // One chord leads into the next: C to F moves a tone or two, not a fourth.
    let c = voiced(0, &[0, 4, 7], CHORD_KEY);
    let f = voiced(5, &[0, 4, 7], c.iter().sum::<i32>() / 3);
    assert_eq!((c, f), (vec![52, 55, 60], vec![53, 57, 60]));

    let mut s = song(vec![pattern(0, 0, 64)]);
    (s.create.project.root, s.create.project.scale) = (0, 1);
    // A section's name is kept before its chord; "Marker 2" names nothing, and the chord takes its place.
    s.create.project.markers =
        vec![Marker { at: 16, name: "Verse".into() }, Marker { at: 32, name: "Marker 2".into() }];
    s.create.cursor = 3;
    let rows: Vec<String> = s.create.more_rows(&s, Page::Chords).into_iter().map(|r| r.label).collect();
    assert_eq!(rows[0], "C  G  Am  F", "the first of C major's: {rows:?}");
    assert_eq!(rows.len(), 6, "nothing to play until a marker names a chord");
    pick(&mut s, Menu::More(Page::Chords), Mo::Chords(0));
    let names = |s: &State| s.create.project.markers.iter().map(|m| (m.at, m.name.clone())).collect::<Vec<_>>();
    let named = |v: &[(u32, &str)]| v.iter().map(|x| (x.0, x.1.to_owned())).collect::<Vec<_>>();
    let first = named(&[(0, "C"), (16, "Verse G"), (32, "Marker 2 Am"), (48, "F")]);
    assert_eq!(names(&s), first, "a bar each from the cursor's, after whatever the marker was called");
    // Over the loop region it goes round, and a chord written before is written over.
    s.create.project.looped = Some((0, 96));
    pick(&mut s, Menu::More(Page::Chords), Mo::Chords(1));
    let now = names(&s);
    assert_eq!(now, named(&[(0, "C"), (16, "Verse Am"), (32, "Marker 2 F"), (48, "G"), (64, "C"), (80, "Am")]));
    // The words that may follow a key are the piano roll's chords, no more and no fewer.
    let ends: std::collections::BTreeSet<&str> = super::super::pianoroll_chords::KNOWN.iter().map(|k| k.1).collect();
    assert_eq!(ends, arrange::CHORD_ENDS.iter().copied().collect());

    // A chord's flag stands inside a section and ends none: the verse is still the verse to its end, a chop on
    // the markers cuts at sections only, the next section built follows the last section named, and a chord's own
    // list offers nothing of sections.
    s.create.project.markers.push(Marker { at: 96, name: "Drop".into() });
    assert_eq!((s.create.section_of(2), s.create.section_of(1)), (Some((32, 96)), Some((16, 32))));
    let rows = |s: &State, n: u16| s.create.rows_of(s, Menu::Marker(n)).len();
    assert_eq!((rows(&s, 1), rows(&s, 3)), (11, 3), "a section's list, and a chord's: play, rename, delete");
    let long = Clip::new(4, 0, 128, Kind::Pattern(0));
    assert_eq!(cuts(&s.create.project, &long, Grid::Marks, 96), [16 * STEP, 32 * STEP, 96 * STEP]);
    s.create.project.markers.pop();
    let kept = s.create.project.clone();
    s.create.project.markers[1].name = "Drop Am".into();
    s.create.project.markers[2].name = "F".into();
    assert_eq!(arrange::next_section(&s.create.project), 4, "after a drop, with chords after its marker: the break");
    // Built where a chord stands already, the section keeps it; and a marker with no name is no chord's to take.
    assert_eq!(arrange::add_next(&mut s.create.project, 0), "Break");
    assert_eq!(s.create.project.markers[4].name, "Break C", "at step 64, where C stood");
    s.create.project.markers.insert(0, Marker { at: 0, name: String::new() });
    assert_eq!(arrange::section_name("Verse Am "), "Verse");
    pick(&mut s, Menu::More(Page::Chords), Mo::NoChords);
    let left: Vec<(u32, &str)> = s.create.project.markers.iter().map(|m| (m.at, m.name.as_str())).collect();
    assert_eq!(left, [(0, ""), (16, "Drop"), (64, "Break")]);
    // The first section has nowhere earlier to go: asked to, it keeps no step of undo.
    let steps = s.create.history.depth();
    s.with_create(|c, s| c.press(s, Cr::Song(Sg::Marker(0, super::super::playlist::Mk::Earlier))));
    assert_eq!(s.create.history.depth(), steps);
    s.create.project = kept;

    // Played on the open channel: a pattern of its own, each chord held to the next marker.
    s.create.project.add_channel("Keys", Sound::Synth { wave: 0, attack: 4, release: 80, glide: 0 });
    let keys = s.create.project.channels.len() - 1;
    s.create.channel = keys;
    pick(&mut s, Menu::More(Page::Chords), Mo::PlayChords);
    let clip = s.create.project.clips.last().unwrap().clone();
    let Kind::Pattern(n) = clip.kind else { panic!("a pattern clip") };
    assert_eq!((clip.track, clip.at, clip.len, n), (1, 0, 96, s.create.project.patterns.len() - 1));
    let pat = &s.create.project.patterns[n];
    assert_eq!((pat.name.as_str(), pat.len), ("Chords", 96));
    let heard: Vec<(u32, u32, u8)> = pat.notes[keys].iter().map(|x| (x.at / STEP, x.len / STEP, x.pitch)).collect();
    assert_eq!(heard.len(), 18, "six triads");
    assert_eq!(heard[..6], [(0, 16, 52), (0, 16, 55), (0, 16, 60), (16, 16, 52), (16, 16, 57), (16, 16, 60)]);
    assert!(pat.notes.iter().enumerate().all(|(c, x)| c == keys || x.is_empty()), "on no other channel");
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.patterns.len(), n, "one step: the pattern and its clip");
    // Read back from the clip it made, bar by bar: the same chords, on markers that had none.
    s.create_key(Key::Char('y'), CTRL);
    s.create.project.markers.clear();
    s.create.choose(vec![1], Some(1));
    pick(&mut s, Menu::More(Page::Chords), Mo::ReadChords);
    let read = named(&[(0, "C/E"), (16, "Am/E"), (32, "F"), (48, "G"), (64, "C/G"), (80, "Am")]);
    assert_eq!(names(&s), read, "as they are turned, the bass after the stroke");
    assert_eq!((chord_of("C/E"), chord_of("Am/E"), chord_of("C/x")), (chord_of("C"), chord_of("Am"), None));
    // A clip of drums has no chord in it, and says so.
    let drums = s.create.project.markers.len();
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chords), Mo::ReadChords);
    assert_eq!(s.create.project.markers.len(), drums);
    // In a minor key the progressions are the minor ones.
    (s.create.project.root, s.create.project.scale) = (9, 2);
    assert_eq!(s.create.more_rows(&s, Page::Chords)[0].label, "Am  F  C  G");
    // A key with flats writes its chords with them.
    (s.create.project.root, s.create.project.scale) = (0, 2);
    assert_eq!(s.create.more_rows(&s, Page::Chords)[0].label, "Cm  Ab  Eb  Bb");
    (s.create.project.root, s.create.project.scale) = (5, 1);
    assert_eq!(s.create.more_rows(&s, Page::Chords)[0].label, "F  C  Dm  Bb");
    // Their bass: the root of each chord, low, on whatever channel is open.
    (s.create.project.root, s.create.project.scale, s.create.channel) = (0, 1, 3);
    s.create.project.markers = [(0, "C"), (16, "Verse Am/E"), (32, "F#m7")]
        .iter()
        .map(|&(at, name)| Marker { at, name: name.into() })
        .collect();
    s.create.project.looped = Some((0, 48));
    pick(&mut s, Menu::More(Page::Chords), Mo::PlayBass);
    let n = s.create.project.patterns.len() - 1;
    let low: Vec<(u32, u32, u8)> =
        s.create.project.patterns[n].notes[3].iter().map(|x| (x.at / STEP, x.len / STEP, x.pitch)).collect();
    assert_eq!(
        (low, s.create.project.patterns[n].name.as_str()),
        (vec![(0, 16, 36), (16, 16, 45), (32, 16, 42)], "Bass line")
    );
    // A marker that names no chord does not stop the one sounding: it is held to the next chord, or the end.
    s.create.project.markers = vec![Marker { at: 0, name: "Am".into() }, Marker { at: 16, name: "Drop".into() }];
    (s.create.project.looped, s.create.channel) = (Some((0, 48)), keys);
    pick(&mut s, Menu::More(Page::Chords), Mo::PlayChords);
    let n = s.create.project.patterns.len() - 1;
    let held = &s.create.project.patterns[n].notes[keys];
    assert!(held.len() == 3 && held.iter().all(|x| (x.at, x.len) == (0, 48 * STEP)), "{held:?}");
    // Taken off again: a marker that only named a chord goes, a section keeps its name.
    s.create.project.markers.push(Marker { at: 32, name: "Verse F#m7".into() });
    pick(&mut s, Menu::More(Page::Chords), Mo::NoChords);
    assert_eq!(names(&s), named(&[(16, "Drop"), (32, "Verse")]));
    let left = s.create.more_rows(&s, Page::Chords);
    assert!(!left.iter().any(|r| r.act == Cr::Song(Sg::More(Mo::PlayChords))), "and nothing is left to play");
}

#[test]
fn a_sounds_loudness_is_drawn_as_a_line_under_it() {
    let dir = std::env::temp_dir().join(format!("create-follow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kick.wav");
    // A hit at the start of each of four seconds, dying away in a quarter of one.
    let hit = |i: usize| {
        let t = (i % 8_000) as f32 / 8_000.0;
        (i as f32 * 0.4).sin() * (-t * 16.0).exp() * 0.5
    };
    let flat: Vec<f32> = (0..8_000 * 4).flat_map(|i| [hit(i); 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 8_000, &flat)).unwrap();
    let mut s = song(vec![Clip::new(0, 8, 32, Kind::Audio(path)), pattern(1, 0, 64)]);
    s.create.project.bpm = 120.0;
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        paint_at(&mut s, DESK.0, DESK.1);
    }
    s.create.choose(vec![0], Some(0));
    let rides = s.create.target();
    pick(&mut s, Menu::More(Page::Sound), Mo::Follow);
    let line = s.create.project.clips.last().unwrap().clone();
    let Kind::Automation { param, points } = &line.kind else { panic!("a line: {:?}", line.kind) };
    assert_eq!((*param, line.track, line.at, line.len), (rides, 2, 8, 32), "under it, on the first track free there");
    assert_eq!(s.create.clip, Some(2), "and it is the one open, to be turned upside down or given another knob");
    let at = |f: f32| crate::create::level_at(points, f);
    // Each second is a quarter of the clip: loud at its start, all but gone before the next.
    for k in 0..4 {
        let start = k as f32 * 0.25;
        assert!(at(start + 0.004) > 0.7, "the hit at {start}: {}", at(start + 0.004));
        assert!(at(start + 0.2) < 0.15, "died away after it: {}", at(start + 0.2));
    }
    assert!(points.len() < 60, "only the points its shape needs: {}", points.len());
    assert!(points.windows(2).all(|p| p[0].at <= p[1].at) && points.iter().all(|p| (0.0..=1.0).contains(&p.level)));
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_loop_said_to_be_so_many_bars_long_is_fitted_to_the_song_by_its_length() {
    let dir = std::env::temp_dir().join(format!("create-bars-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("loop.wav");
    // Four seconds: two bars at 120 BPM, one at 60.
    let flat: Vec<f32> = (0..8_000 * 4).flat_map(|i| [(i as f32 * 0.3).sin() * 0.4; 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 8_000, &flat)).unwrap();
    let mut lp = Clip::new(0, 16, 32, Kind::Audio(path));
    (lp.speed, lp.fades) = (1.0, (4, 8));
    let mut s = song(vec![lp, pattern(1, 0, 16)]);
    s.create.project.bpm = 120.0;
    assert!(s.create.more_rows(&s, Page::Bars).is_empty(), "not read yet, there is no length to go by");
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        paint_at(&mut s, DESK.0, DESK.1);
    }
    s.create.choose(vec![0, 1], Some(0));
    let labels: Vec<String> = s.create.more_rows(&s, Page::Bars).into_iter().map(|r| r.label).collect();
    assert_eq!(labels, ["1 bar: 60.0 BPM", "2 bars: 120.0 BPM", "4 bars: 240.0 BPM"], "8 bars would be 480 BPM");
    pick(&mut s, Menu::More(Page::Bars), Mo::Bars(1));
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.fit, c.tempo, c.at, c.len, c.fades), (true, 60.0, 16, 16, (2, 4)), "one bar of the song");
    assert!(s.create.more_rows(&s, Page::Bars)[0].on, "and the list shows which it is taken as");
    pick(&mut s, Menu::More(Page::Bars), Mo::Bars(4));
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.tempo, c.len), (240.0, 64), "four bars, from one: four times the steps");
    // The song can take the tempo the loop is taken to have: 240, and the loop plays as it is.
    assert_eq!(s.create.project.bpm, 120.0);
    let says = s.create.more_rows(&s, Page::Sound);
    assert!(says.iter().any(|r| r.label == "The song takes its tempo: 240 BPM"), "what it would take");
    pick(&mut s, Menu::More(Page::Sound), Mo::Lead);
    assert_eq!(
        (s.create.project.bpm, s.create.project.clips[0].tempo, s.create.project.clips[0].len),
        (240.0, 240.0, 64)
    );
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.bpm, 120.0);
    // In three four a bar is twelve steps, and the same sound a faster loop for as many bars.
    s.create.project.sig = (3, 4);
    pick(&mut s, Menu::More(Page::Bars), Mo::Bars(2));
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.tempo, c.len), (90.0, 24));
    for _ in 0..3 {
        s.create_key(Key::Char('z'), CTRL);
    }
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.fit, c.len, c.fades), (false, 32, (4, 8)));
    // Not fitted and known to be at 60: the song takes that, and the clip the steps its four seconds are then.
    (s.create.project.clips[0].tempo, s.create.project.sig) = (60.0, (4, 4));
    pick(&mut s, Menu::More(Page::Sound), Mo::Lead);
    let c = s.create.project.clips[0].clone();
    assert_eq!((s.create.project.bpm, c.fit, c.at, c.len), (60.0, true, 16, 16), "the same sound, in fewer steps");
    // Fitted by hand with no tempo said, at double speed, and 120 heard in it: the song takes what was heard, and
    // at plain speed the clip takes twice the steps for the sound it played.
    let Kind::Audio(path) = c.kind.clone() else { panic!("a sound") };
    s.create.list.waves.tell(&path, (Some(120.0), None));
    (s.create.project.clips[0].tempo, s.create.project.clips[0].speed) = (0.0, 2.0);
    pick(&mut s, Menu::More(Page::Sound), Mo::Lead);
    let c = s.create.project.clips[0].clone();
    assert_eq!((s.create.project.bpm, c.tempo, c.speed, c.len), (120.0, 120.0, 1.0, 32));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_silences_are_cut_out_of_a_sound_and_what_is_heard_stays_where_it_was() {
    let dir = std::env::temp_dir().join(format!("create-strip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, hush) = (dir.join("take.wav"), dir.join("hush.wav"));
    // A phrase for a second, two of silence, two phrases a breath apart to the fifth second, then nothing.
    let sung = |t: f32| (0.0..1.0).contains(&t) || (3.0..3.5).contains(&t) || (3.6..5.0).contains(&t);
    let voice = |i: usize| {
        let t = i as f32 / 44_100.0;
        if sung(t) { (t * 220.0 * std::f32::consts::TAU).sin() * 0.5 } else { 0.0 }
    };
    let flat: Vec<f32> = (0..44_100 * 8).flat_map(|i| [voice(i); 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    std::fs::write(&hush, crate::sounds::wav(2, 44_100, &vec![0.0; 44_100 * 2])).unwrap();
    let take = Clip::new(0, 16, 64, Kind::Audio(path));
    let mut s = song(vec![take.clone(), pattern(1, 0, 16), Clip::new(2, 0, 8, Kind::Audio(hush))]);
    // A step is an eighth of a second.
    s.create.project.bpm = 120.0;
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        paint_at(&mut s, DESK.0, DESK.1);
    }
    s.create.choose(vec![0, 1, 2], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Strip);
    let heard: Vec<Clip> = s.create.project.clips.iter().filter(|c| c.track == 0).cloned().collect();
    let secs = |t: u32| (f64::from(t) / f64::from(STEP) - 16.0) * 0.125;
    let spans: Vec<(f64, f64)> = heard.iter().map(|c| (secs(c.at_ticks()), secs(c.end_ticks()))).collect();
    let near = |a: f64, b: f64| (a - b).abs() < 0.02;
    assert_eq!(spans.len(), 2, "the breath of a tenth of a second is no silence: {spans:?}");
    assert!(near(spans[0].0, 0.0) && near(spans[0].1, 1.1), "the first phrase and its tail: {spans:?}");
    assert!(near(spans[1].0, 2.98) && near(spans[1].1, 5.1), "the other two, from just before: {spans:?}");
    for c in &heard {
        assert_eq!(c.offset_ticks(), c.at_ticks() - take.at_ticks(), "each plays what the clip played there");
    }
    assert_eq!(s.create.project.clips.len(), 3, "the pattern is left whole; the clip of nothing but silence is gone");
    assert_eq!(s.create.chosen_clips().len(), 2);
    // Nothing more to cut out keeps no step: one undo brings it all back.
    pick(&mut s, Menu::More(Page::Chop), Mo::Strip);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips[0], take);
    assert_eq!(s.create.project.clips.len(), 3);
    // A sound next to nothing, a hiss before a silence, is not told from its silence: it is left, and it says so.
    let hiss = dir.join("hiss.wav");
    let low: Vec<f32> = (0..44_100 * 2).flat_map(|i| [if i < 44_100 { 0.02 } else { 0.0 }; 2]).collect();
    std::fs::write(&hiss, crate::sounds::wav(2, 44_100, &low)).unwrap();
    let mut s = song(vec![Clip::new(0, 0, 16, Kind::Audio(hiss))]);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        paint_at(&mut s, DESK.0, DESK.1);
    }
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Strip);
    assert_eq!((s.create.project.clips.len(), s.create.project.clips[0].len), (1, 16));
    assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("faint")), "{:?}", s.toast);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_library_song_is_cut_and_marked_where_its_sections_start() {
    use structure::Section;
    let dir = std::env::temp_dir().join(format!("create-form-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("song.wav");
    // 32 seconds at 120 BPM: an intro and a verse of four bars, a drop of eight.
    let flat: Vec<f32> = (0..8_000 * 32).flat_map(|i| [(i as f32 * 0.3).sin() * 0.4; 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 8_000, &flat)).unwrap();
    let part = |from, to, label| Section {
        from,
        to,
        label,
        confidence: 1.0,
        group: 0,
        energy: 0.5,
        vocal: 0.0,
        edge: None,
        lines: (0, 0),
    };
    let sections = vec![part(0, 4, Label::Intro), part(4, 8, Label::Verse), part(8, 16, Label::Drop)];
    let lp = |from, bars, take, score| structure::Loop { from, bars, take, score };
    let loops = vec![lp(4, 2, structure::Take::Full, 0.6), lp(8, 8, structure::Take::Drums, 0.9)];
    // Four bars of C, four of A minor, four of nothing clear, four of F: the keys of each chord loud, the rest low.
    let heard = |keys: &[usize]| std::array::from_fn(|k| if keys.contains(&k) { 230 } else { 40 });
    let bars = [heard(&[0, 4, 7]), heard(&[9, 0, 4]), [128u8; 12], heard(&[5, 9, 0])];
    let chroma: Vec<[u8; 12]> = bars.iter().flat_map(|b| [*b; 4]).collect();
    assert_eq!(
        (triad_of(&chroma[0]), triad_of(&chroma[4]), triad_of(&chroma[8])),
        (Some((0, false)), Some((9, true)), None)
    );
    let form = Arc::new(Structure { bar: 2.0, first: 0.0, sections, loops, chroma, ..Structure::default() });
    let mut s = song(vec![Clip::new(0, 16, 256, Kind::Audio(path.clone())), pattern(1, 0, 16)]);
    s.create.project.bpm = 120.0;
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        paint_at(&mut s, DESK.0, DESK.1);
    }
    s.create.choose(vec![0], Some(0));
    paint_at(&mut s, DESK.0, DESK.1);
    let asks = |s: &State, m: Mo| s.create.more_rows(s, Page::Sound).iter().any(|r| r.act == Cr::Song(Sg::More(m)));
    assert!(!asks(&s, Mo::Marks), "a song Flow has not read has no sections to offer");
    s.create.list.form = Some((path.clone(), Some(form.clone()), crate::clock::now()));
    assert!(asks(&s, Mo::Marks));

    pick(&mut s, Menu::More(Page::Sound), Mo::Marks);
    let marks: Vec<(u32, &str)> = s.create.project.markers.iter().map(|m| (m.at, m.name.as_str())).collect();
    assert_eq!(marks, [(16, "Intro"), (80, "Verse"), (144, "Drop")], "eight seconds are four bars of the song");
    pick(&mut s, Menu::More(Page::Sound), Mo::Marks);
    assert_eq!(s.create.project.markers.len(), 3, "marked already, nothing is put twice");

    // The chords heard in it, on the markers where they change; a section keeps its name before its chord.
    pick(&mut s, Menu::More(Page::Chords), Mo::HearChords);
    let marks: Vec<(u32, &str)> = s.create.project.markers.iter().map(|m| (m.at, m.name.as_str())).collect();
    assert_eq!(marks, [(16, "Intro C"), (80, "Verse Am"), (144, "Drop"), (208, "F")], "no chord where none is clear");
    s.create_key(Key::Char('z'), CTRL);
    // Moved by the clip's pitch: two semitones up it is D, B minor and G.
    s.create.project.clips[0].pitch = 2.0;
    pick(&mut s, Menu::More(Page::Chords), Mo::HearChords);
    let marks: Vec<(u32, &str)> = s.create.project.markers.iter().map(|m| (m.at, m.name.as_str())).collect();
    assert_eq!(marks, [(16, "Intro D"), (80, "Verse Bm"), (144, "Drop"), (208, "G")]);
    s.create_key(Key::Char('z'), CTRL);
    s.create.project.clips[0].pitch = 0.0;

    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Sections));
    let pieces = |s: &State| {
        let on = s.create.project.clips.iter().filter(|c| c.track == 0);
        let mut v: Vec<(u32, u32, String)> = on.map(|c| (c.at, c.len, c.name.clone())).collect();
        v.sort();
        v
    };
    let named = |v: &[(u32, u32, &str)]| v.iter().map(|x| (x.0, x.1, x.2.to_owned())).collect::<Vec<_>>();
    assert_eq!(pieces(&s), named(&[(16, 64, "Intro"), (80, 64, "Verse"), (144, 128, "Drop")]));
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(pieces(&s), named(&[(16, 256, "")]), "the cut and the names are one step");

    // Started somewhere in a bar of its song, it is put on the nearest bar line of it: where it plays from moves,
    // the clip does not.
    for (from, on) in [(5, 0), (11, 16), (38, 32), (16, 16)] {
        s.create.project.clips[0].offset = from;
        s.create.choose(vec![0, 1], Some(0));
        pick(&mut s, Menu::More(Page::Sound), Mo::OnBar);
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.at, c.len, c.offset), (16, 256, on), "from {from} steps into the song");
    }
    s.create.project.clips[0].offset = 0;
    s.create.history = crate::create::History::default();

    // Its loops, the best first: the clip is trimmed to one and stays where it starts.
    s.create.choose(vec![0], Some(0));
    assert_eq!(s.create.more_rows(&s, Page::Loops)[0].label, "8 bars from bar 9, good for its drums");
    pick(&mut s, Menu::More(Page::Loops), Mo::Loop(0));
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.at, c.len, c.offset), (16, 128, 128), "the eight bars of the drop, from the clip's start");
    pick(&mut s, Menu::More(Page::Loops), Mo::Loop(1));
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.at, c.len, c.offset), (16, 32, 64), "two bars of the verse");
    s.create_key(Key::Char('z'), CTRL);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(pieces(&s), named(&[(16, 256, "")]));
    // Fitted, its tempo is listened for, and what is heard is waited for: every machine hears the same. Trimmed to
    // the loop, it keeps the tempo heard, and two bars of the song at that tempo are its length.
    s.create.project.clips[0].fit = true;
    let from = std::time::Instant::now();
    while (s.create.list.waves.get(&path, true).1.is_none() || s.create.list.waves.busy())
        && from.elapsed().as_secs() < 30
    {
        std::thread::sleep(std::time::Duration::from_millis(2));
        paint_at(&mut s, DESK.0, DESK.1);
    }
    assert_eq!(s.create.list.waves.get(&path, true).1, Some(182.0));
    pick(&mut s, Menu::More(Page::Loops), Mo::Loop(1));
    let c = s.create.project.clips[0].clone();
    assert_eq!((c.len, c.offset, c.tempo), (48, 97, 182.0));
    s.create_key(Key::Char('z'), CTRL);
    s.create.project.clips[0].fit = false;

    // Played backwards the drop comes first, and each piece is still called by what is heard in it.
    s.create.project.clips[0].reverse = true;
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Sections));
    assert_eq!(pieces(&s), named(&[(16, 128, "Drop"), (144, 64, "Verse"), (208, 64, "Intro")]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hits_become_cuts_where_the_clip_plays_them_forwards_or_backwards() {
    // 1000 frames a step; the clip starts two steps into the file and is six steps long.
    let mut c = Clip::new(0, 10, 6, Kind::Audio("a.wav".into()));
    c.offset = 2;
    let hits = [0, 1900, 3000, 3100, 5500, 7990, 9000];
    let cuts = |c: &Clip| hit_cuts(c, &hits, 10_000, 1000.0);
    assert_eq!(cuts(&c), [11 * STEP, 13 * STEP + 12], "those inside it, one for two a breath apart, none at its ends");
    c.reverse = true;
    assert_eq!(cuts(&c), [12 * STEP + 12, 14 * STEP + 22], "the file's end first: 4500 and 6900 frames into it");
}

#[test]
fn an_audio_clip_is_chopped_where_its_sound_hits() {
    let dir = std::env::temp_dir().join(format!("create-hits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drums.wav");
    // A drum every half second for two seconds, each dying away in a tenth.
    let drum = |i: usize| {
        let t = (i % 22_050) as f32 / 44_100.0;
        (t * 180.0 * std::f32::consts::TAU).sin() * (-t * 40.0).exp() * 0.8
    };
    let flat: Vec<f32> = (0..88_200).flat_map(|i| [drum(i); 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    let mut s = song(vec![Clip::new(0, 16, 16, Kind::Audio(path)), pattern(1, 0, 64)]);
    // A step is an eighth of a second, so a drum every four steps.
    s.create.project.bpm = 120.0;
    let wait = |s: &mut State| {
        let from = std::time::Instant::now();
        while (s.create.list.waves.busy() || s.create.list.hits.is_some()) && from.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            paint_at(s, DESK.0, DESK.1);
        }
    };
    wait(&mut s);
    s.create.choose(vec![0, 1], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Hits));
    wait(&mut s);
    let drums: Vec<(usize, u32, u32)> = places(&s).into_iter().filter(|c| c.0 == 0).collect();
    assert_eq!(drums.len(), 4, "{drums:?}");
    for (k, d) in drums.iter().enumerate() {
        assert!(d.1.abs_diff((16 + 4 * k as u32) * STEP) <= 2, "piece {k} starts on its drum: {drums:?}");
    }
    assert_eq!(s.create.project.clips.len(), 5, "the pattern clip chosen with it is left whole");
    assert_eq!(s.create.chosen_clips().len(), 4);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips.len(), 2);
    // Found while a finger holds a clip by its place, the hits wait for it to lift before anything is cut.
    // The finger is down before the next frame, which could already take what was heard on a fast machine.
    s.create.choose(vec![0], Some(0));
    s.create.open_menu(Menu::More(Page::Chop), (300.0, 200.0));
    paint_at(&mut s, DESK.0, DESK.1);
    let act = Cr::Song(Sg::More(Mo::Chop(Grid::Hits)));
    let n = s.create.list.rows.iter().position(|r| r.act == act).unwrap();
    tap(&mut s, Cr::Song(Sg::Row(n as u16)));
    s.create.list.hold = Some(super::super::playlist::Hold::Erase);
    let heard = |s: &State| s.create.list.hits.as_ref().is_some_and(|h| h.0.lock().is_ok_and(|g| g.is_some()));
    let from = std::time::Instant::now();
    while !heard(&s) && from.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(heard(&s), "listened to in time: {:?}", s.create.list.hits.is_some());
    assert_eq!(s.create.project.clips.len(), 2, "nothing cut under the finger");
    s.create.list.hold = None;
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!(s.create.project.clips.len(), 5, "cut as the finger lifts");
    s.create_key(Key::Char('z'), CTRL);
    // A pattern clip has no such row.
    s.create.choose(vec![1], Some(1));
    assert!(!s.create.more_rows(&s, Page::Chop).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Chop(Grid::Hits)))));
    assert!(!s.create.moving());
    s.create.list.hits = Some((Arc::default(), Vec::new(), s.create.arrangement_open()));
    assert!(s.create.moving(), "the view keeps coming round while a sound is listened to");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_chop_that_cuts_nothing_or_far_too_much_leaves_the_song_as_it_is() {
    let mut s = song(vec![pattern(0, 0, 16), pattern(1, 0, 4096)]);
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
    assert_eq!(s.create.project.clips.len(), 2, "a bar long, it has no bar line inside");
    s.create.choose(vec![1], Some(1));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Step));
    assert_eq!(s.create.project.clips.len(), 2, "4096 pieces is not what anybody meant");
    assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("4096")), "and it says why");
    let before = s.create.project.clips.clone();
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips, before, "nothing was kept for undo, as nothing changed");
}

#[test]
fn clips_are_chosen_by_what_they_play_by_mute_from_the_cursor_and_the_other_way_round() {
    let ride = |n| Kind::Automation { param: ParamId::new(n, Slot::Strip, STRIP_GAIN), points: Vec::new() };
    let mut s = song(vec![
        pattern(0, 0, 16),
        Clip::new(1, 0, 16, Kind::Audio("a.wav".into())),
        pattern(0, 32, 16),
        Clip::new(1, 32, 16, Kind::Audio("b.wav".into())),
        Clip::new(2, 0, 16, ride(1)),
        Clip::new(2, 16, 16, ride(2)),
        Clip::new(2, 48, 16, ride(1)),
    ]);
    s.create.project.add_pattern();
    s.create.project.clips.push(Clip::new(3, 0, 16, Kind::Pattern(1)));
    s.create.project.clips[3].mute = true;
    for (lead, alike) in [(0, vec![0, 2]), (1, vec![1]), (4, vec![4, 6]), (7, vec![7])] {
        s.create.choose(vec![lead], Some(lead));
        pick(&mut s, Menu::More(Page::Choose), Mo::Alike);
        assert_eq!(s.create.chosen_clips(), alike, "what plays the same as clip {lead}");
        assert_eq!(s.create.clip, Some(lead), "the one asked from still leads");
    }
    s.create.choose(vec![0, 2], Some(0));
    assert!(s.create_key(Key::Char('I'), SHIFT));
    assert_eq!(s.create.chosen_clips(), [1, 3, 4, 5, 6, 7], "all but the two");
    pick(&mut s, Menu::More(Page::Choose), Mo::Muted);
    assert_eq!(s.create.chosen_clips(), [3]);
    s.create.cursor = 32;
    pick(&mut s, Menu::More(Page::Choose), Mo::After);
    assert_eq!(s.create.chosen_clips(), [2, 3, 6], "those that start at bar 3 or later");

    // The chosen alone: every other clip muted in one step, and all heard again in another.
    s.create.choose(vec![1, 4], Some(1));
    pick(&mut s, Menu::More(Page::Choose), Mo::Only);
    let muted = |s: &State| s.create.project.clips.iter().map(|c| c.mute).collect::<Vec<_>>();
    assert_eq!(muted(&s), [true, false, true, true, false, true, true, true]);
    pick(&mut s, Menu::More(Page::Choose), Mo::Only);
    pick(&mut s, Menu::More(Page::Choose), Mo::Unmute);
    assert!(muted(&s).iter().all(|m| !m));
    s.create_key(Key::Char('z'), CTRL);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(muted(&s), [false, false, false, true, false, false, false, false], "two steps, as they were");

    // A locked track's clips are never chosen, so nothing done next can change them.
    s.create.project.track_mut(0).fixed = true;
    pick(&mut s, Menu::More(Page::Choose), Mo::After);
    assert_eq!(s.create.chosen_clips(), [3, 6]);
    // In a group, the whole group comes along.
    (s.create.project.clips[4].group, s.create.project.clips[5].group) = (1, 1);
    s.create.choose(vec![6], Some(6));
    pick(&mut s, Menu::More(Page::Choose), Mo::Alike);
    assert_eq!(s.create.chosen_clips(), [4, 5, 6]);
}

#[test]
fn pieces_that_play_on_from_one_another_are_joined_into_the_clip_they_were() {
    let ride = Kind::Automation {
        param: ParamId::new(1, Slot::Strip, STRIP_GAIN),
        points: vec![Point::new(0.0, 0.2), Point::new(0.3, 0.9), Point::new(1.0, 0.1)],
    };
    let mut sound = Clip::new(0, 4, 32, Kind::Audio("a.wav".into()));
    (sound.fades, sound.offset, sound.gain) = ((4, 3), 3, 0.7);
    let line = Clip::new(1, 0, 32, ride);
    let mut s = song(vec![sound.clone(), line.clone(), pattern(2, 0, 16), pattern(2, 16, 16), pattern(3, 32, 16)]);
    for i in [0, 1] {
        s.create.choose(vec![i], Some(i));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Beat));
        assert_eq!(s.create.chosen_clips().len(), 8);
        pick(&mut s, Menu::More(Page::Chop), Mo::Join);
        assert_eq!(s.create.project.clips.len(), 5, "eight pieces, one clip again");
        assert_eq!(s.create.chosen_clips(), [i]);
    }
    assert_eq!(s.create.project.clips[0], sound, "as it was: its fades, where it plays from, its gain");
    let Kind::Automation { points, .. } = &s.create.project.clips[1].kind else { panic!("a line") };
    let Kind::Automation { points: was, .. } = &line.kind else { panic!("a line") };
    for k in 0..=64 {
        let f = k as f32 / 64.0;
        let (now, then) = (crate::create::level_at(points, f), crate::create::level_at(was, f));
        assert!((now - then).abs() < 1e-3, "the line at {f}: {now} for {then}");
    }

    // A piece turned by hand since is not of the run any more: what is before it joins, and what is after.
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
    let third = s.create.project.clips.iter().position(|c| c.track == 0 && c.at == 16).unwrap();
    s.create.project.clips[third].gain = 0.2;
    s.create.choose((0..s.create.project.clips.len()).collect(), None);
    pick(&mut s, Menu::More(Page::Chop), Mo::Join);
    assert_eq!(places(&s)[..2], [(0, 4 * STEP, 12 * STEP), (0, 16 * STEP, 16 * STEP)], "bars 2 on are apart still");
    // A pattern laid end to end comes round where the next clip starts: one long clip of it; another track's
    // clip stays its own.
    assert_eq!(places(&s)[3..], [(1, 0, 32 * STEP), (2, 0, 32 * STEP), (3, 32 * STEP, 16 * STEP)]);
    let n = s.create.project.clips.len();
    pick(&mut s, Menu::More(Page::Chop), Mo::Join);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips.len(), n + 1, "nothing more to join kept no step: undo took the join back");

    // Two lines of one knob that were never one: each held its level to where they meet, and joined they still do.
    let knob = ParamId::new(1, Slot::Strip, STRIP_GAIN);
    let held = |at, len, points: Vec<Point>| Clip::new(5, at, len, Kind::Automation { param: knob, points });
    s.create.project.clips = vec![held(0, 16, vec![Point::new(0.0, 0.75)]), held(16, 16, vec![Point::new(0.5, 0.25)])];
    s.create.choose(vec![0, 1], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Join);
    let Kind::Automation { points, .. } = &s.create.project.clips[0].kind else { panic!("a line") };
    let levels: Vec<f32> = [0.1, 0.49, 0.51, 0.9].iter().map(|&f| crate::create::level_at(points, f)).collect();
    assert_eq!((s.create.project.clips.len(), levels), (1, vec![0.75, 0.75, 0.25, 0.25]), "a step, not a slope");
    // A pattern with a channel that goes round on its own count does not come round whole: its clips stay two.
    s.create.project.patterns[0].loops = vec![3];
    s.create.project.clips = vec![pattern(0, 0, 16), pattern(0, 16, 16)];
    s.create.choose(vec![0, 1], Some(0));
    pick(&mut s, Menu::More(Page::Chop), Mo::Join);
    assert_eq!(s.create.project.clips.len(), 2);
}

#[test]
fn everything_the_song_plays_is_listed_once_with_its_clips_to_choose() {
    let ride = |n| Kind::Automation {
        param: ParamId::new(n, Slot::Strip, STRIP_GAIN),
        points: vec![crate::create::Point::new(0.5, 0.5)],
    };
    let mut s = song(vec![
        pattern(0, 0, 16),
        Clip::new(1, 0, 16, Kind::Audio("loops/Break.wav".into())),
        pattern(0, 400, 16),
        Clip::new(2, 0, 16, ride(1)),
        Clip::new(1, 32, 16, Kind::Audio("loops/Break.wav".into())),
        Clip::new(2, 16, 16, ride(1)),
    ]);
    let fill = s.create.project.add_pattern();
    s.create.project.patterns[fill].name = "Fill".into();
    let rows: Vec<String> = s.create.more_rows(&s, Page::Sources).into_iter().map(|r| r.label).collect();
    let break_row = rows.iter().position(|l| l == "Break  x2").expect("the sound, once, with its two clips");
    assert_eq!(rows.iter().filter(|l| l.ends_with("x2")).count(), 3, "the pattern, the sound and the knob: {rows:?}");
    assert!(rows.contains(&"Fill  x0".to_owned()), "a pattern nothing plays yet is there to be placed");
    pick(&mut s, Menu::More(Page::Sources), Mo::Source(break_row as u16));
    assert_eq!(s.create.chosen_clips(), [1, 4]);
    pick(&mut s, Menu::More(Page::Sources), Mo::Source(0));
    assert_eq!(s.create.chosen_clips(), [0, 2]);
    pick(&mut s, Menu::More(Page::Sources), Mo::Source(fill as u16));
    assert_eq!((s.create.place, s.create.pattern), (0, fill), "the next touch places it");
    assert_eq!(s.create.chosen_clips(), [0, 2], "and what was chosen stays");
}

#[test]
fn clips_off_the_grid_are_put_on_the_snap_by_their_starts_or_both_ends() {
    let mut s = song(vec![pattern(0, 0, 16), pattern(1, 0, 16), pattern(2, 16, 16)]);
    s.create.list.snap = 3;
    s.create.project.clips[0].set_ticks(100, 400, 7);
    s.create.project.clips[1].set_ticks(40, 300, 0);
    s.create.choose(vec![0, 1, 2], Some(0));
    pick(&mut s, Menu::More(Page::Place), Mo::Snap(false));
    assert_eq!(places(&s), [(0, 96, 400), (1, 0, 300), (2, 384, 384)], "starts to the nearest beat, lengths kept");
    assert_eq!(s.create.project.clips[0].offset_ticks(), 7, "and what it plays from");
    assert!(s.create_key(Key::Char('Q'), SHIFT));
    assert_eq!(places(&s), [(0, 96, 384), (1, 0, 288), (2, 384, 384)], "ends to the nearest beat as well");
    s.create_key(Key::Char('z'), CTRL);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(places(&s), [(0, 100, 400), (1, 40, 300), (2, 384, 384)]);
    s.create_key(Key::Char('y'), CTRL);
    s.create_key(Key::Char('y'), CTRL);

    // A pattern made longer since: its clips take its length, each from the pattern's start.
    s.create.project.patterns[0].resize(32);
    s.create.project.clips[2].offset = 4;
    s.create.choose(vec![1, 2], Some(2));
    pick(&mut s, Menu::More(Page::Place), Mo::Whole);
    assert_eq!(places(&s), [(0, 96, 384), (1, 0, 768), (2, 384, 768)]);
    assert_eq!(s.create.project.clips[2].offset, 0);
    pick(&mut s, Menu::More(Page::Place), Mo::Whole);
    s.create_key(Key::Char('z'), CTRL);
    s.create.project.patterns[0].resize(16);
    s.create.project.clips[2].offset = 0;
    assert_eq!(places(&s), [(0, 96, 384), (1, 0, 288), (2, 384, 384)], "asked twice, one step to take back");

    // To the cursor, together: the earliest starts there and the others keep their distance from it.
    s.create.cursor = 64;
    s.create.choose(vec![0, 2], Some(2));
    pick(&mut s, Menu::More(Page::Place), Mo::Here);
    assert_eq!(places(&s), [(0, 64 * STEP, 384), (1, 0, 288), (2, 64 * STEP + 288, 384)]);
    pick(&mut s, Menu::More(Page::Place), Mo::Here);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(places(&s), [(0, 96, 384), (1, 0, 288), (2, 384, 384)], "there already kept no step");
    s.create.choose(vec![0, 1, 2], Some(0));

    // On the grid already, nothing is kept for undo; a clip shorter than half the snap stays one snap long.
    assert!(s.create_key(Key::Char('q'), NONE));
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(places(&s), [(0, 96, 400), (1, 0, 300), (2, 384, 384)], "the undo took back the ends, not a no-op");
    s.create.project.clips[2].set_ticks(390, 20, 0);
    s.create.choose(vec![2], Some(2));
    pick(&mut s, Menu::More(Page::Place), Mo::Snap(true));
    assert_eq!(places(&s)[2], (2, 384, 96));
}

#[test]
fn the_chosen_clips_are_repeated_to_the_end_of_the_loop_region_or_the_song() {
    let mut s = song(vec![pattern(0, 0, 16), pattern(1, 8, 16), pattern(2, 0, 160)]);
    (s.create.project.clips[0].group, s.create.project.clips[1].group) = (1, 1);
    s.create.project.looped = Some((0, 60));
    s.create.choose(vec![0], Some(0));
    assert_eq!(s.create.chosen_clips(), [0, 1], "the group of two, a bar and a half from end to end");
    pick(&mut s, Menu::More(Page::Place), Mo::Fill);
    let on = |s: &State, t: usize| -> Vec<(u32, u32)> {
        let mut v: Vec<_> = s.create.project.clips.iter().filter(|c| c.track == t).map(|c| (c.at, c.len)).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(on(&s, 0), [(0, 16), (24, 16), (48, 12)], "again every bar and a half, the last cut at the loop's end");
    assert_eq!(on(&s, 1), [(8, 16), (32, 16), (56, 4)]);
    let groups: Vec<u32> = s.create.project.clips.iter().filter(|c| c.track == 0).map(|c| c.group).collect();
    assert!(groups.iter().all(|&g| g > 0) && groups[0] != groups[1] && groups[1] != groups[2], "{groups:?}");
    assert_eq!(s.create.chosen_clips().len(), 6, "all of them chosen");
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips.len(), 3);

    // No loop region past them: to the end of the song.
    s.create.project.looped = Some((0, 8));
    s.create.choose(vec![0], Some(0));
    pick(&mut s, Menu::More(Page::Place), Mo::Fill);
    assert_eq!(on(&s, 0).last(), Some(&(144, 16)), "bar 10 is the song's last");
    assert_eq!(on(&s, 1).last(), Some(&(152, 8)), "cut where the song ends");
    // Reaching the end already, there is nothing to fill.
    let n = s.create.project.clips.len();
    s.create.choose(vec![2], Some(2));
    pick(&mut s, Menu::More(Page::Place), Mo::Fill);
    assert_eq!(s.create.project.clips.len(), n);
    // Ending a little short of a step, as a piece cut on a hit does, the last clip of the song still reaches its
    // end: the rest of that step is no room to fill.
    s.create.project.clips = vec![pattern(0, 0, 16)];
    s.create.project.clips[0].set_ticks(0, 16 * STEP - 7, 0);
    (s.create.project.looped, s.create.clip) = (None, Some(0));
    pick(&mut s, Menu::More(Page::Place), Mo::Fill);
    assert_eq!(s.create.project.clips.len(), 1);
}

#[test]
fn chosen_clips_play_another_pattern_or_the_sound_picked_instead() {
    let audio = |t, name: &str| Clip::new(t, 0, 32, Kind::Audio(name.into()));
    let mut s = song(vec![pattern(0, 0, 16), pattern(0, 16, 8), audio(1, "a.wav"), audio(2, "b.wav")]);
    s.create.list.matching = false;
    let n = s.create.project.add_pattern();
    s.create.project.patterns[n].name = "Fill".into();
    s.create.project.clips[2].takes = vec!["a.wav".into(), "a2.wav".into()];
    s.create.choose(vec![0, 1, 2], Some(0));
    s.create.open_menu(Menu::Clip, (300.0, 200.0));
    paint_at(&mut s, DESK.0, DESK.1);
    let rows = &s.create.list.rows;
    assert!(rows.iter().any(|r| r.act == Cr::Song(Sg::Menu(Menu::More(Page::Patterns)))), "offered for a pattern");
    pick(&mut s, Menu::More(Page::Patterns), Mo::Play(n as u16));
    let kinds = |s: &State| s.create.project.clips.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&s)[..3], [Kind::Pattern(n), Kind::Pattern(n), Kind::Audio("a.wav".into())]);
    assert_eq!(places(&s)[..2], [(0, 0, 384), (0, 384, 192)], "each as long as it was");

    // Audio takes the sound picked in Browse; the row is there only when one is picked that it does not play.
    s.create.choose(vec![2, 3], Some(2));
    assert!(!s.create.more_rows(&s, Page::Sound).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Sound))));
    s.create.picked = Some(("Break".into(), "b.wav".into()));
    pick(&mut s, Menu::More(Page::Sound), Mo::Sound);
    assert_eq!(kinds(&s)[2..], [Kind::Audio("b.wav".into()), Kind::Audio("b.wav".into())]);
    assert!(s.create.project.clips[2].takes.is_empty(), "the takes of the old sound go with it");
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips[2].takes.len(), 2);
}

#[test]
fn an_audio_clip_is_brought_to_full_level_by_its_loudest_sample() {
    assert_eq!((full(0.5), full(1.0), full(0.25), full(0.0)), (2.0, 1.0, LOUDEST, LOUDEST));
    let dir = std::env::temp_dir().join(format!("create-level-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("quiet.wav");
    let flat: Vec<f32> = (0..44_100).flat_map(|i| [(i as f32 * 0.05).sin() * 0.8; 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    let mut s = song(vec![Clip::new(0, 0, 16, Kind::Audio(path)), pattern(1, 0, 16)]);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        s.create.list.waves.collect();
    }
    s.create.choose(vec![0, 1], Some(0));
    pick(&mut s, Menu::More(Page::Sound), Mo::Level);
    let gain = s.create.project.clips[0].gain;
    assert!((gain - 1.25).abs() < 0.01, "0.8 at its loudest: {gain}");
    assert_eq!(s.create.project.clips[1].gain, 1.0, "a pattern clip has no level of its own");
    // Asked again it is there already, and keeps no step: one undo takes the gain back.
    pick(&mut s, Menu::More(Page::Sound), Mo::Level);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.clips[0].gain, 1.0);
    let _ = std::fs::remove_dir_all(dir);
}
