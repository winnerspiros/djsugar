//! The SONG section by touch, mouse and keys, on a phone's screen and a desktop's.

use super::playlist::{Ar, Ct, Kn, Lk, Mk, Sg, Tm, Tool, Tr, Typed};
use super::playlist_auto::Au;
use super::playlist_menu::Menu;
use super::tests::{paint_at, tap};
use super::*;
use djsugar_studio::automation::Ease;
use djsugar_studio::param::STRIP_PAN;

const PHONE: (f32, f32) = (915.0, 412.0);
const DESK: (f32, f32) = (1600.0, 1000.0);

fn song((w, h): (f32, f32)) -> State {
    let mut s = State::new(None, |_| None, None, 48_000);
    s.view = View::Create;
    s.create.section = SONG;
    paint_at(&mut s, w, h);
    s
}

/// Where step `step` of track `track` is on the screen, `down` of the way down its row.
fn on(s: &State, step: f32, track: f32, down: f32) -> (f32, f32) {
    let (g, (y, h)) = (s.create.lanes, s.create.track_box(track as usize));
    (g.r.x + (step - g.x0) * g.px, y + (track.fract() + down) * h)
}

fn drag(s: &mut State, t: Cr, from: (f32, f32), to: (f32, f32)) {
    s.create_press(t, from);
    s.create_drag(t, to.0, to.1);
    s.create_release(t, to);
}

/// The row that does `act` picked from the open list `menu`, by touch.
fn pick(s: &mut State, size: (f32, f32), menu: Menu, act: Cr) {
    s.create.open_menu(menu, (300.0, 200.0));
    paint_at(s, size.0, size.1);
    let n = s.create.list.rows.iter().position(|r| r.act == act).unwrap_or_else(|| panic!("{act:?} is in {menu:?}"));
    tap(s, Cr::Song(Sg::Row(n as u16)));
    paint_at(s, size.0, size.1);
}

fn clip(s: &mut State, act: Ct) {
    let menu = match act {
        Ct::Colour(_) => Menu::Colour,
        Ct::Curve(_) => Menu::Fade,
        Ct::Take(_) => Menu::Take,
        _ => Menu::Clip,
    };
    pick(s, DESK, menu, Cr::Song(Sg::Clip(act)));
}

fn places(s: &State) -> Vec<(usize, u32, u32)> {
    s.create.project.clips.iter().map(|c| (c.track, c.at, c.len)).collect()
}

const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, meta: false };
const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, meta: false };

#[test]
fn a_pattern_is_put_on_the_bar_and_moved_on_the_beat() {
    for size in [PHONE, DESK] {
        let mut s = song(size);
        let at = on(&s, 20.0, 1.0, 0.7);
        s.create_press(Cr::Lane, at);
        s.create_release(Cr::Lane, at);
        assert_eq!(places(&s)[1], (1, 16, 16), "put on the bar touched");
        let (a, b) = (on(&s, 22.0, 1.0, 0.7), on(&s, 30.4, 2.0, 0.7));
        drag(&mut s, Cr::Lane, a, b);
        assert_eq!(places(&s)[1], (2, 24, 16), "moved with the finger, by beats");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(places(&s)[1], (1, 16, 16), "in one step back");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(places(&s).len(), 1);
    }
}

#[test]
fn both_edges_of_a_clip_are_pulled_and_an_edge_uncovers_what_it_hid() {
    let mut s = song(DESK);
    s.create.project.clips[0] = Clip::new(0, 16, 32, Kind::Pattern(0));
    paint_at(&mut s, DESK.0, DESK.1);
    let (a, b) = (on(&s, 47.7, 0.0, 0.7), on(&s, 55.7, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(places(&s), [(0, 16, 40)]);
    let (a, b) = (on(&s, 16.3, 0.0, 0.7), on(&s, 20.3, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips[0];
    assert_eq!((c.at, c.len, c.offset), (20, 36, 4), "the pattern plays on from where it is cut");
    let (a, b) = (on(&s, 20.3, 0.0, 0.7), on(&s, 8.3, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips[0];
    assert_eq!((c.at, c.len, c.offset), (8, 48, 8), "pulled out past its start it loops back round");
}

#[test]
fn a_box_chooses_clips_that_move_copy_group_and_go_together() {
    let mut s = song(DESK);
    s.create.project.clips = (0..3).map(|k| Clip::new(k, k as u32 * 16, 16, Kind::Pattern(0))).collect();
    paint_at(&mut s, DESK.0, DESK.1);
    s.create_key(Key::Char('e'), Mods::default());
    assert_eq!(s.create.list.tool, Tool::Select);
    let (a, b) = (on(&s, 17.0, 2.9, 0.0), on(&s, 45.0, 1.0, 0.2));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(s.create.chosen_clips(), [1, 2]);
    s.create_key(Key::Char('p'), Mods::default());
    let (a, b) = (on(&s, 20.0, 1.0, 0.7), on(&s, 4.0, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(places(&s), [(0, 0, 16), (0, 0, 16), (1, 16, 16)], "both, a bar back and a track up");
    let (a, b) = (on(&s, 20.0, 1.0, 0.7), on(&s, 0.0, 0.0, 0.7));
    s.create_key(Key::Char('z'), CTRL);
    s.create.choose(vec![1, 2], Some(1));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(places(&s)[1..], [(0, 0, 16), (1, 16, 16)], "never off the start");
    s.create_key(Key::Char('b'), CTRL);
    assert_eq!(places(&s)[3..], [(0, 32, 16), (1, 48, 16)], "again right after themselves");
    s.create_key(Key::Char('g'), CTRL);
    s.create.choose(Vec::new(), None);
    s.create.choose(vec![3], Some(3));
    assert_eq!(s.create.chosen_clips(), [3, 4], "one of a group brings the rest");
    s.create_key(Key::Char('c'), CTRL);
    s.create.cursor = 64;
    s.create_key(Key::Char('v'), CTRL);
    assert_eq!(places(&s)[5..], [(0, 64, 16), (1, 80, 16)]);
    s.wheel_mods = SHIFT;
    let (a, b) = (on(&s, 66.0, 0.0, 0.7), on(&s, 66.0, 4.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    s.wheel_mods = Mods::default();
    assert_eq!(places(&s)[5..], [(0, 64, 16), (1, 80, 16), (4, 64, 16), (5, 80, 16)], "Shift drags copies");
    s.create_key(Key::Delete, Mods::default());
    assert_eq!(places(&s).len(), 7);
    s.create_key(Key::Char('a'), CTRL);
    assert_eq!(s.create.chosen_clips().len(), 7);
    s.create_key(Key::Left, SHIFT);
    assert_eq!(places(&s)[0].1, 0, "held at the start");
}

#[test]
fn the_tools_paint_slice_slip_mute_and_erase() {
    let mut s = song(DESK);
    let tool = |s: &mut State, t| pick(s, DESK, Menu::Tool, Cr::Song(Sg::Tool(t)));
    tool(&mut s, Tool::Paint);
    let (a, b) = (on(&s, 2.0, 1.0, 0.7), on(&s, 60.0, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let mut on_track: Vec<u32> = places(&s).iter().filter(|c| c.0 == 1).map(|c| c.1).collect();
    on_track.sort_unstable();
    assert_eq!(on_track, [0, 16, 32, 48], "painted along, one after another");
    tool(&mut s, Tool::Slice);
    let (a, b) = (on(&s, 8.0, 0.0, 0.5), on(&s, 8.0, 1.0, 0.5));
    drag(&mut s, Cr::Lane, a, b);
    let halves: Vec<_> =
        s.create.project.clips.iter().filter(|c| c.len == 8).map(|c| (c.track, c.at, c.offset)).collect();
    assert_eq!(halves.len(), 4, "both tracks cut: {halves:?}");
    assert!(halves.contains(&(0, 8, 8)) && halves.contains(&(1, 8, 8)));
    tool(&mut s, Tool::Slip);
    let (a, b) = (on(&s, 20.0, 1.0, 0.7), on(&s, 16.0, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = s.create.project.clips.iter().find(|c| c.track == 1 && c.at == 16).unwrap();
    assert_eq!((c.offset, c.len), (4, 16), "what plays moves, the clip stays");
    tool(&mut s, Tool::Mute);
    let (a, b) = (on(&s, 20.0, 1.0, 0.7), on(&s, 36.0, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(s.create.project.clips.iter().filter(|c| c.mute).count(), 2);
    tool(&mut s, Tool::Erase);
    drag(&mut s, Cr::Lane, a, b);
    assert!(s.create.project.clips.iter().all(|c| !c.mute), "the muted two are gone");
}

#[test]
fn snap_off_moves_a_clip_finer_than_a_sixteenth() {
    let mut s = song(DESK);
    let off = Cr::Song(Sg::Snap(playlist::SNAPS_OF_SONG.len() as u8 - 1));
    pick(&mut s, DESK, Menu::Snap, off);
    let (a, b) = (on(&s, 4.0, 0.0, 0.7), on(&s, 9.5, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips[0];
    assert!((c.at_ticks() as i32 - 132).abs() <= 1 && c.len_ticks() == 16 * STEP, "{} ticks", c.at_ticks());
}

#[test]
fn a_tap_on_the_chosen_clip_and_a_hold_open_its_list() {
    let mut s = song(PHONE);
    let at = on(&s, 4.0, 0.0, 0.7);
    for _ in 0..2 {
        s.create_press(Cr::Lane, at);
        s.create_release(Cr::Lane, at);
        crate::clock::pass(LONG_PRESS * 2);
    }
    paint_at(&mut s, PHONE.0, PHONE.1);
    assert_eq!(s.create.list.menu, Some(Menu::Clip));
    let small = s.hits.iter().filter(|h| matches!(h.target, Target::Create(Cr::Song(Sg::Row(_)))));
    let out = small
        .clone()
        .find(|h| h.rect.h < TOUCH || h.rect.y + h.rect.h > PHONE.1 + 0.5 || h.rect.x + h.rect.w > PHONE.0);
    assert!(small.count() > 8 && out.is_none(), "every row fits the phone, 48 dp high: {out:?}");
    s.create_press(Cr::Song(Sg::Shut), (5.0, 300.0));
    assert_eq!(s.create.list.menu, None);
    s.create_hold(Cr::Lane, at);
    assert_eq!(s.create.list.menu, Some(Menu::Clip));
    s.create.shut_menu();
    // Held on an empty row, the clip just put down becomes a box.
    let (a, b) = (on(&s, 40.0, 1.0, 0.5), on(&s, 2.0, 0.0, 0.5));
    s.create_press(Cr::Lane, a);
    assert_eq!(places(&s).len(), 2);
    s.create_hold(Cr::Lane, a);
    s.create_drag(Cr::Lane, b.0, b.1);
    s.create_release(Cr::Lane, b);
    assert_eq!((places(&s).len(), s.create.chosen_clips()), (1, vec![0]));
}

#[test]
fn a_finger_held_on_the_song_opens_lists_and_draws_boxes() {
    let mut s = song(PHONE);
    let hold = |s: &mut State, at: (f32, f32)| {
        s.pointer_down(1, at.0, at.1);
        crate::clock::pass(std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64));
        s.tick();
        paint_at(s, PHONE.0, PHONE.1);
    };
    // Held on a clip, its list opens, and lifting the finger leaves it open; a row tapped does what it says.
    let at = on(&s, 4.0, 0.0, 0.6);
    hold(&mut s, at);
    s.pointer_up(1, at.1);
    paint_at(&mut s, PHONE.0, PHONE.1);
    assert_eq!((s.create.list.menu, s.create.clip), (Some(Menu::Clip), Some(0)));
    let mute = Cr::Song(Sg::Clip(Ct::Mute));
    let n = s.create.list.rows.iter().position(|r| r.act == mute).unwrap();
    let r = s.rect_of(Target::Create(Cr::Song(Sg::Row(n as u16)))).unwrap();
    s.pointer_down(1, r.x + 20.0, r.y + 20.0);
    s.pointer_up(1, r.y + 20.0);
    assert!(s.create.project.clips[0].mute && s.create.list.menu.is_none());
    // Held on an empty row, then dragged: a box over the clip, and no clip left behind.
    s.create.choose(Vec::new(), None);
    paint_at(&mut s, PHONE.0, PHONE.1);
    let (a, b) = (on(&s, 40.0, 2.0, 0.5), on(&s, 2.0, 0.0, 0.5));
    hold(&mut s, a);
    s.pointer_move(1, b.0, b.1);
    s.pointer_up(1, b.1);
    assert_eq!((places(&s).len(), s.create.chosen_clips()), (1, vec![0]));
}

#[test]
fn a_finger_moves_the_song_and_taps_place_choose_and_then_move_clips() {
    let mut s = song(PHONE);
    s.create.project.clips.push(Clip::new(0, 400, 16, Kind::Pattern(0)));
    paint_at(&mut s, PHONE.0, PHONE.1);
    let swipe = |s: &mut State, a: (f32, f32), b: (f32, f32)| {
        s.pointer_down(1, a.0, a.1);
        for k in 1..=4 {
            let f = k as f32 / 4.0;
            s.pointer_move(1, a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            paint_at(s, PHONE.0, PHONE.1);
        }
        s.pointer_up(1, b.1);
    };
    let back = |s: &mut State| {
        s.create.list.pan = Default::default();
        s.create.song_x = 0.0;
        paint_at(s, PHONE.0, PHONE.1);
    };
    // Over an empty row and over a clip not chosen the song goes with the finger, and glides on once let go.
    let (was, px) = (places(&s), s.create.song_px);
    let (a, b) = (on(&s, 60.0, 1.0, 0.5), on(&s, 40.0, 1.0, 0.5));
    swipe(&mut s, a, b);
    let let_go = s.create.song_x;
    assert!((let_go - 20.0).abs() < 1.0 && places(&s) == was, "{let_go} at {px}");
    assert!(s.create_moving(), "it glides");
    for _ in 0..200 {
        paint_at(&mut s, PHONE.0, PHONE.1);
    }
    assert!(s.create.song_x > let_go + 1.0 && !s.create_moving(), "on, and to a stop: {}", s.create.song_x);
    back(&mut s);
    let (a, b) = (on(&s, 12.0, 0.0, 0.6), on(&s, 8.0, 0.0, 0.6));
    swipe(&mut s, a, b);
    assert_eq!(places(&s), was, "a clip is not carried off by a finger passing");
    back(&mut s);
    // A tap chooses it; then the finger moves it, and by an edge as wide as a finger finds.
    let at = on(&s, 4.0, 0.0, 0.6);
    s.pointer_down(1, at.0, at.1);
    s.pointer_up(1, at.1);
    assert_eq!(s.create.clip, Some(0));
    paint_at(&mut s, PHONE.0, PHONE.1);
    let (a, b) = (on(&s, 6.0, 0.0, 0.7), on(&s, 22.0, 1.0, 0.7));
    swipe(&mut s, a, b);
    assert_eq!(places(&s)[0], (1, 16, 16));
    let end = on(&s, 32.0, 1.0, 0.7);
    swipe(&mut s, (end.0 - 18.0, end.1), (end.0 - 18.0 + 16.0 * px, end.1));
    assert_eq!(places(&s)[0], (1, 16, 32));
    let at = on(&s, 66.0, 2.0, 0.5);
    s.pointer_down(1, at.0, at.1);
    s.pointer_up(1, at.1);
    assert_eq!(places(&s)[2], (2, 64, 16), "a tap on an empty row puts one down");
}

#[test]
fn alt_moves_freely_and_a_clip_tapped_twice_opens() {
    let mut s = song(DESK);
    s.wheel_mods = Mods { alt: true, ..Mods::default() };
    let (a, b) = (on(&s, 4.0, 0.0, 0.7), on(&s, 9.5, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    assert!((s.create.project.clips[0].at_ticks() as i32 - 132).abs() <= 1, "between the lines");
    s.wheel_mods = Mods::default();
    // A press that takes hold of nothing leaves nothing on either.
    s.create.project.track_mut(4).fixed = true;
    s.wheel_mods = Mods { alt: true, ..Mods::default() };
    let locked = on(&s, 4.0, 4.0, 0.5);
    drag(&mut s, Cr::Lane, locked, locked);
    s.wheel_mods = Mods::default();
    let at = s.create.project.clips[0].at_ticks();
    s.create_key(Key::Left, SHIFT);
    assert_eq!(s.create.project.clips[0].at_ticks(), at - s.create.move_snap(), "the snap is back for the keys");
    s.create_key(Key::Left, Mods { alt: true, ..SHIFT });
    assert_eq!(s.create.project.clips[0].at_ticks(), at - s.create.move_snap() - 1, "with Alt by the least");
    s.create_key(Key::Char('z'), CTRL);
    s.create_key(Key::Char('z'), CTRL);
    s.create_key(Key::Char('z'), CTRL);
    let px = s.create.song_px;
    s.create_key(Key::PageUp, Mods::default());
    assert!(s.create.song_px > px);
    s.create_key(Key::PageDown, Mods::default());
    paint_at(&mut s, DESK.0, DESK.1);
    // Tapped, then again a while after: its list. Twice at once: what it plays.
    s.create.choose(Vec::new(), None);
    let at = on(&s, 4.0, 0.0, 0.7);
    let tap = |s: &mut State| {
        s.create_press(Cr::Lane, at);
        s.create_release(Cr::Lane, at);
    };
    tap(&mut s);
    crate::clock::pass(LONG_PRESS * 2);
    tap(&mut s);
    assert_eq!((s.create.list.menu, s.create.section), (Some(Menu::Clip), SONG));
    s.create.shut_menu();
    crate::clock::pass(LONG_PRESS * 2);
    tap(&mut s);
    tap(&mut s);
    assert_eq!((s.create.list.menu, s.create.section), (None, RACK), "a pattern of steps opens in the rack");
}

#[test]
fn a_marker_mutes_its_section_and_changes_the_tempo_and_metre_there() {
    let mut s = song(DESK);
    s.create.project.clips = (0..3).map(|k| Clip::new(0, k * 16, 16, Kind::Pattern(0))).collect();
    for at in [16, 32] {
        s.create.project.toggle_marker(at);
    }
    for m in [Mk::Mute, Mk::Tempo, Mk::Metre] {
        pick(&mut s, DESK, Menu::Marker(0), Cr::Song(Sg::Marker(0, m)));
    }
    let p = &s.create.project;
    assert_eq!(p.clips.iter().map(|c| c.mute).collect::<Vec<_>>(), [false, true, false]);
    assert_eq!((p.tempo.clone(), p.metre.clone()), (vec![(16, 124.0)], vec![(16, (3, 4))]));
    pick(&mut s, DESK, Menu::Marker(0), Cr::Song(Sg::Marker(0, Mk::Mute)));
    assert!(s.create.project.clips.iter().all(|c| !c.mute), "and heard again");
}

#[test]
fn clips_split_mute_colour_merge_and_get_patterns_of_their_own() {
    let mut s = song(DESK);
    s.create.project.clips[0].len = 32;
    s.create.clip = Some(0);
    clip(&mut s, Ct::Split);
    assert_eq!(places(&s), [(0, 0, 16), (0, 16, 16)], "on the bar");
    clip(&mut s, Ct::Mute);
    clip(&mut s, Ct::Colour(3));
    assert!(s.create.project.clips[0].mute && s.create.project.clips[0].colour == 3);
    clip(&mut s, Ct::Mute);
    clip(&mut s, Ct::Unique);
    assert_eq!(s.create.project.patterns.len(), 2);
    assert_ne!(s.create.project.clips[0].kind, s.create.project.clips[1].kind);
    s.create_key(Key::Char('a'), CTRL);
    clip(&mut s, Ct::Merge);
    assert_eq!(places(&s), [(0, 0, 32)], "two patterns in one");
    let Kind::Pattern(n) = s.create.project.clips[0].kind else { panic!("a pattern") };
    let kick = &s.create.project.patterns[n].steps[0];
    assert_eq!(kick.iter().filter(|&&v| v > 0).count(), 8, "both bars' kicks");
    assert!(s.rect_of(Target::Create(Cr::Song(Sg::Turn(Kn::Gain)))).is_none(), "a pattern has no audio knobs");
    clip(&mut s, Ct::Parts);
    assert_eq!(places(&s), [(0, 0, 32), (1, 0, 32), (2, 0, 32)], "the kick, the snare and the hat apart");
}

#[test]
fn an_audio_clip_fades_turns_stretches_and_takes_its_takes() {
    let mut s = song(DESK);
    s.create.project.clips.push(Clip::new(1, 0, 32, Kind::Audio("/t/a.opus".into())));
    s.create.clip = Some(1);
    for t in [Ct::Reverse, Ct::Fit, Ct::Curve(1)] {
        clip(&mut s, t);
    }
    let c = &s.create.project.clips[1];
    assert!(c.reverse && c.fit && c.curve == 1, "{c:?}");
    let (a, b) = (on(&s, 0.1, 1.0, 0.15), on(&s, 4.1, 1.0, 0.15));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(s.create.project.clips[1].fades, (4, 0), "the fade in pulled by its handle");
    let turn = |s: &mut State, k: Kn, by: f32| {
        paint_at(s, DESK.0, DESK.1);
        let r = s.rect_of(Target::Create(Cr::Song(Sg::Turn(k)))).expect("the clip's knobs");
        assert!(r.w >= TOUCH && r.h >= TOUCH);
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        drag(s, Cr::Song(Sg::Turn(k)), at, (at.0, at.1 - by));
    };
    turn(&mut s, Kn::Gain, 55.0);
    turn(&mut s, Kn::Pitch, 55.0);
    turn(&mut s, Kn::Pan, -110.0);
    let c = &s.create.project.clips[1];
    assert_eq!((c.gain, c.pitch, c.clip_pan), (1.5, 12.0, -1.0));
    let r = s.rect_of(Target::Create(Cr::Song(Sg::Turn(Kn::Pitch)))).unwrap();
    for _ in 0..2 {
        let at = (r.x + 20.0, r.y + 20.0);
        drag(&mut s, Cr::Song(Sg::Turn(Kn::Pitch)), at, at);
    }
    assert_eq!(s.create.project.clips[1].pitch, 0.0, "tapped twice, back to plain");
    clip(&mut s, Ct::Plain);
    pick(&mut s, DESK, Menu::Look, Cr::Song(Sg::Clip(Ct::Stretch)));
    let (a, b) = (on(&s, 31.7, 1.0, 0.7), on(&s, 15.7, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips[1];
    assert_eq!((c.len, c.speed), (16, 2.0), "half as long, twice as fast");
    // Cut 8 steps in, it is stretched and sped up from the same place of its sound.
    s.create.project.clips[1] = Clip { offset: 8, ..Clip::new(1, 16, 16, Kind::Audio("/t/a.opus".into())) };
    let (a, b) = (on(&s, 31.7, 1.0, 0.7), on(&s, 47.7, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips[1];
    assert_eq!((c.at, c.len, c.speed, c.offset), (16, 32, 0.5, 16), "half as fast, so twice as far in");
    s.create.project.clips[1].len = 16;
    paint_at(&mut s, DESK.0, DESK.1);
    let (a, b) = (on(&s, 16.2, 1.0, 0.7), on(&s, 24.2, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips[1];
    assert_eq!((c.at, c.len, c.speed, c.offset), (24, 8, 1.0, 8), "by its start as by its end");
    turn(&mut s, Kn::Speed, 55.0);
    let c = &s.create.project.clips[1];
    assert_eq!((c.speed, c.offset), (2.0, 4), "the knob keeps the place too");
    s.create.project.add_take(Some(1), "/t/b.opus".into(), 0, 0);
    clip(&mut s, Ct::Take(0));
    assert_eq!(s.create.project.clips[1].kind, Kind::Audio("/t/a.opus".into()), "back to the first take");
}

#[test]
fn audio_dropped_over_audio_fades_across() {
    let mut s = song(DESK);
    let audio = |at| Clip::new(1, at, 32, Kind::Audio("/t/a.opus".into()));
    s.create.project.clips = vec![audio(0), audio(64)];
    paint_at(&mut s, DESK.0, DESK.1);
    let (a, b) = (on(&s, 70.0, 1.0, 0.7), on(&s, 30.0, 1.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    let c = &s.create.project.clips;
    assert_eq!((c[1].at, c[0].fades, c[1].fades), (24, (0, 8), (8, 0)));
}

/// A file of `secs` of sound the library knows as `bpm` in `key`.
fn measured(dir: &std::path::Path, name: &str, secs: f32, bpm: f32, key: Option<(u8, bool)>) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    let flat: Vec<f32> = (0..(secs * 44_100.0) as u32).flat_map(|i| [(i as f32 * 0.03).sin() * 0.4; 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    let key = key.map(|(tonic, minor)| sugar_analysis::Key { tonic, minor });
    crate::library::meta_cache::put(&path, crate::library::Meta { bpm, key, secs });
    path
}

#[test]
fn a_library_song_lands_in_the_songs_time_and_key() {
    let dir = std::env::temp_dir().join(format!("create-match-{}", std::process::id()));
    let path = measured(&dir, "Tune.wav", 16.0, 120.0, Some((2, true)));
    let mut s = song(DESK);
    // A beat with a melody in C minor at 124: the song in D minor comes down two semitones.
    s.create.project.patterns[0].notes[4] = vec![Note::new(0, STEP, 60, 100)];
    let at = on(&s, 33.0, 2.0, 0.5);
    s.with_create(|c, s| c.drop_audio(s, "Tune", path.clone(), at));
    let c = s.create.project.clips.last().unwrap().clone();
    assert_eq!((c.at, c.track, c.fit, c.tempo, c.pitch), (32, 2, true, 120.0, -2.0));
    assert_eq!(c.len, 128, "sixteen seconds at 120 are eight bars, whatever the song's tempo");
    // Heard at twice its tempo: set right it plays half as fast, over half the steps.
    let last = s.create.project.clips.len() - 1;
    s.create.choose(vec![last], Some(last));
    clip(&mut s, Ct::Halve);
    let c = &s.create.project.clips[last];
    assert_eq!((c.tempo, c.len, c.fit), (60.0, 64, true));
    clip(&mut s, Ct::Twice);
    assert_eq!(s.create.project.clips[last].len, 128);
    // Alone in an empty project it gives the project its tempo and key.
    s.create.project = crate::create::template(0);
    s.create.project.clips.clear();
    s.with_create(|c, s| c.audio_at_cursor(s, "Tune", path.clone()));
    let p = &s.create.project;
    assert_eq!((p.bpm, p.root, crate::create::SCALES[p.scale].0), (120.0, 2, "Minor"));
    assert_eq!((p.clips[0].pitch, p.clips[0].len), (0.0, 128));
    // A hit is played as it is.
    let hit = measured(&dir, "Hit.wav", 0.5, 120.0, None);
    s.with_create(|c, s| c.audio_at_cursor(s, "Hit", hit));
    assert!(!s.create.project.clips[1].fit);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_song_splits_into_a_group_of_stems_kept_in_step() {
    let mut s = song(DESK);
    let tune = PathBuf::from("/t/Tune.opus");
    let whole = Clip { fit: true, tempo: 98.0, pitch: 3.0, offset: 16, ..Clip::new(0, 32, 64, Kind::Audio(tune)) };
    s.create.project.clips = vec![whole.clone(), Clip::new(1, 0, 16, Kind::Pattern(0))];
    let stems =
        ["drums", "bass", "other", "vocals"].map(|n| (format!("Tune {n}"), PathBuf::from(format!("/t/{n}.opus"))));
    s.create.list.stems =
        Some(("Tune".into(), Arc::new(Mutex::new(Some(Ok(stems.to_vec())))), whole, s.create.arrangement_open()));
    paint_at(&mut s, DESK.0, DESK.1);
    let p = &s.create.project;
    assert_eq!(places(&s), [(5, 0, 16), (1, 32, 64), (2, 32, 64), (3, 32, 64), (4, 32, 64)], "tracks opened for them");
    let of = |k: usize| (p.clips[k].tempo, p.clips[k].pitch, p.clips[k].offset);
    assert_eq!((of(1), of(2)), ((98.0, 0.0, 16), (98.0, 3.0, 16)), "one tempo for all; drums keep their pitch");
    let names: Vec<String> = (0..5).map(|t| s.create.track_name(t)).collect();
    assert_eq!(names, ["Tune", "drums", "bass", "other", "vocals"]);
    assert!(!p.track(0).under && (1..5).all(|t| p.track(t).under));
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(places(&s).len(), 2, "undone in one step");
}

#[test]
fn an_automation_line_is_drawn_moved_eased_and_shaped() {
    let mut s = song(DESK);
    let pan = ParamId::new(1, Slot::Strip, STRIP_PAN);
    pick(&mut s, DESK, Menu::KnobsOf(1, false, false), Cr::Song(Sg::Knob(pan)));
    let at = on(&s, 2.0, 1.0, 0.7);
    s.create_press(Cr::Lane, at);
    s.create_release(Cr::Lane, at);
    let points = |s: &State| match &s.create.project.clips[1].kind {
        Kind::Automation { param, points } => (*param, points.clone()),
        k => panic!("{k:?}"),
    };
    let (param, v) = points(&s);
    assert_eq!(param, pan);
    assert!(v.iter().all(|q| (q.level - 0.5).abs() < 0.01), "it starts where the knob is: {v:?}");
    paint_at(&mut s, DESK.0, DESK.1);
    // Drawn by hand: a point where touched, more along the drag.
    let (low, high) = (on(&s, 8.0, 1.0, 0.94), on(&s, 30.0, 1.0, 0.3));
    drag(&mut s, Cr::Lane, low, high);
    let (_, v) = points(&s);
    assert!(v.windows(2).all(|w| w[0].at <= w[1].at), "in order: {v:?}");
    assert!(v.iter().any(|q| q.level < 0.1) && v.iter().any(|q| q.level > 0.9), "{v:?}");
    // The point at step 30 moved down; tapped, its line's list opens.
    let to = on(&s, 30.0, 1.0, 0.6);
    drag(&mut s, Cr::Lane, high, to);
    assert!(points(&s).1.iter().all(|q| q.level < 0.8));
    s.create_press(Cr::Lane, to);
    s.create_release(Cr::Lane, to);
    assert_eq!(s.create.list.menu, Some(Menu::Ease));
    pick(&mut s, DESK, Menu::Ease, Cr::Song(Sg::Auto(Au::Ease(Ease::Hold))));
    assert!(points(&s).1.iter().any(|q| q.ease == Ease::Hold));
    // The handle in the middle of a rise pulled up bends it early.
    if let Kind::Automation { points, .. } = &mut s.create.project.clips[1].kind {
        *points = playlist_auto::shape(0, 64, 0);
    }
    paint_at(&mut s, DESK.0, DESK.1);
    let (whole, half) = (playlist_draw::inside(Rect::new(0.0, 2.0, 1.0, s.create.lanes.row - 5.0)), 0.45);
    let down = (whole.y + half * whole.h) / s.create.lanes.row;
    let (a, b) = (on(&s, 32.0, 1.0, down), on(&s, 32.0, 1.0, down - 0.6));
    drag(&mut s, Cr::Lane, a, b);
    assert!(matches!(points(&s).1[0].ease, Ease::Curve(t) if t < -0.3), "{:?}", points(&s).1);
    pick(&mut s, DESK, Menu::Rate, Cr::Song(Sg::Auto(Au::Rate(2))));
    pick(&mut s, DESK, Menu::Shape, Cr::Song(Sg::Auto(Au::Shape(4))));
    assert_eq!(points(&s).1.len(), 9, "a sine a bar over four bars");
    let volume = ParamId::new(0, Slot::Strip, STRIP_GAIN);
    pick(&mut s, DESK, Menu::KnobsOf(0, false, true), Cr::Song(Sg::Auto(Au::Ride(volume))));
    assert_eq!(points(&s).0, volume);
    // Its title still moves it.
    let (a, b) = (on(&s, 20.0, 1.0, 0.15), on(&s, 36.0, 1.0, 0.15));
    drag(&mut s, Cr::Lane, a, b);
    assert_eq!(places(&s)[1], (1, 16, 64));
}

#[test]
fn a_pitch_is_ridden_from_the_list_of_knobs_and_heard_as_it_rises() {
    use crate::create::{CHANNEL_PITCH, SONG_PITCH, TEMPO};
    let mut s = song(DESK);
    pick(&mut s, DESK, Menu::Knobs(false), Cr::Song(Sg::Knob(SONG_PITCH)));
    assert_eq!(s.create.list.target, Some(SONG_PITCH));
    assert!(!s.create.knobs_of(4, true).is_empty());
    let id = ParamId::new(4, Slot::Source, CHANNEL_PITCH);
    pick(&mut s, DESK, Menu::KnobsOf(4, true, false), Cr::Song(Sg::Knob(id)));
    let n = s.create.project.clips.len();
    s.create.automate(&mut State::new(None, |_| None, None, 48_000), TEMPO);
    assert_eq!(s.create.project.clips.len(), n, "the tempo keeps its own lane");
    // A bass note under a line from its own pitch up two octaves.
    let p = &mut s.create.project;
    p.clips = vec![Clip::new(0, 0, 32, Kind::Pattern(0))];
    p.patterns[0] = crate::create::Pattern::new("Bass".into(), p.channels.len(), 32);
    p.patterns[0].notes[4] = vec![crate::create::Note::new(0, 32 * STEP, 45, 110)];
    // How often the sound swings over in the last quarter of the note.
    let swings = |p: &crate::create::Project| {
        let out = crate::create::render::render(p, What::Song, 44_100);
        let beat = (60.0 / p.bpm * 44_100.0) as usize;
        let left: Vec<f32> = out.chunks(2).skip(6 * beat).take(beat).map(|f| f[0]).collect();
        left.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
    };
    let plain = swings(p);
    let points = vec![crate::create::Point::new(0.0, 0.5), crate::create::Point::new(1.0, 1.0)];
    p.clips.push(Clip::new(1, 0, 32, Kind::Automation { param: id, points }));
    let risen = swings(p);
    assert!(plain > 20 && risen > plain * 2, "{risen} for {plain}");
}

#[test]
fn a_point_and_a_clips_knob_are_typed_in_their_own_units() {
    let mut s = song(DESK);
    let param = ParamId::new(1, Slot::Strip, STRIP_GAIN);
    let points = [0.0, 0.5, 1.0].map(|at| crate::create::Point::new(at, 0.5)).to_vec();
    let p = &mut s.create.project;
    p.clips.push(Clip::new(1, 0, 32, Kind::Automation { param, points }));
    p.clips.push(Clip { offset: 8, ..Clip::new(2, 0, 32, Kind::Audio("/t/a.opus".into())) });
    let write = |s: &mut State, text: &str| {
        *s.create.typed_mut() = text.into();
        s.create.typed_end(true);
    };
    s.create.choose(vec![1], Some(1));
    s.create.list.point = 1;
    pick(&mut s, DESK, Menu::Ease, Cr::Song(Sg::Type(Typed::Point)));
    write(&mut s, "-6 dB");
    assert_eq!(s.create.song_value(Typed::Point).as_deref(), Some("-6.0"));
    let Kind::Automation { points, .. } = &s.create.project.clips[1].kind else { panic!() };
    assert_eq!((points[0].level, points[2].level), (0.5, 0.5), "the others stay");
    // An audio clip's knob held still is typed, for every clip chosen.
    s.create.choose(vec![2], Some(2));
    paint_at(&mut s, DESK.0, DESK.1);
    for (k, text, want) in [(Kn::Pitch, "0.5", 0.5), (Kn::Speed, "200%", 2.0), (Kn::Pan, "-30", -0.3)] {
        let t = Cr::Song(Sg::Turn(k));
        let r = s.rect_of(Target::Create(t)).unwrap();
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_hold(t, at);
        s.create_release(t, at);
        write(&mut s, text);
        assert_eq!(k.of(&s.create.project.clips[2]), want);
    }
    assert_eq!(s.create.project.clips[2].offset, 4, "twice as fast from the same place");
    // Looked at and left, the value is not rounded to what is shown, and there is nothing to undo.
    s.create.project.clips[2].speed = 4.0 / 3.0;
    let kept = s.create.history_len();
    let t = Cr::Song(Sg::Turn(Kn::Speed));
    s.create_hold(t, (0.0, 0.0));
    assert_eq!(s.create.typed(), "133");
    s.create.typed_end(true);
    assert_eq!((s.create.project.clips[2].speed, s.create.history_len()), (4.0 / 3.0, kept));
}

#[test]
fn a_box_cuts_out_what_it_holds() {
    let mut s = song(DESK);
    let group = 3;
    s.create.project.clips = [0, 1, 2]
        .map(|t| Clip { group: if t < 2 { group } else { 0 }, ..Clip::new(t, 0, 64, Kind::Pattern(0)) })
        .into();
    s.create.list.tool = Tool::Select;
    let draw = |s: &mut State| {
        s.create.choose(Vec::new(), None);
        paint_at(s, DESK.0, DESK.1);
        // From an empty track up over two tracks, a beat either way to the snap.
        let (a, b) = (on(s, 47.6, 3.0, 0.5), on(s, 16.3, 1.0, 0.5));
        drag(s, Cr::Lane, a, b);
    };
    draw(&mut s);
    assert!(s.create.box_cuts().is_some());
    pick(&mut s, DESK, Menu::Clip, Cr::Song(Sg::Clip(Ct::SplitBox)));
    let chosen: Vec<_> = s.create.chosen_clips().iter().map(|&i| places(&s)[i]).collect();
    assert_eq!(chosen, [(1, 16, 32), (2, 16, 32)], "what was in it, without the group's first clip");
    let mut all = places(&s);
    all.sort_unstable();
    assert_eq!(all[0], (0, 0, 64));
    assert_eq!(all[1..4], [(1, 0, 16), (1, 16, 32), (1, 48, 16)]);
    assert!(s.create.box_cuts().is_none(), "done once");
    s.create_key(Key::Delete, Mods::default());
    assert_eq!(places(&s).len(), 5);
    for _ in 0..2 {
        s.create_key(Key::Char('z'), CTRL);
    }
    assert_eq!(places(&s).len(), 3, "undone in two steps");
}

#[test]
fn a_dropped_sound_goes_where_it_is_let_go_and_never_onto_a_locked_track() {
    let mut s = song(DESK);
    let path = std::path::PathBuf::from("/t/hit.wav");
    for t in [0, 1] {
        s.create.project.track_mut(t).fixed = true;
    }
    s.create.project.track_mut(2).content = true;
    s.create.project.clips.push(Clip::new(2, 0, 16, Kind::Pattern(0)));
    let n = s.create.project.clips.len();
    let put = |s: &mut State, track: f32| {
        let at = on(s, 37.0, track, 0.5);
        s.with_create(|c, s| c.drop_audio(s, "Hit", path.clone(), at));
    };
    put(&mut s, 1.0);
    assert_eq!(s.create.project.clips.len(), n, "a locked track takes nothing");
    put(&mut s, 2.0);
    let c = s.create.project.clips.last().unwrap();
    assert_eq!((c.at, c.track, &c.kind), (32, 2, &Kind::Audio(path.clone())), "itself, whatever the track keeps to");
    assert_eq!(s.create.free_track(200, 16), 2, "the first that is not locked");
}

#[test]
fn a_slice_turned_round_or_fitted_plays_the_same_part_of_its_sound() {
    let dir = std::env::temp_dir().join(format!("create-slice-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Tune.wav");
    // Eight seconds: 64 steps at 120.
    std::fs::write(&path, crate::sounds::wav(2, 8_000, &vec![0.1; 8 * 8_000 * 2])).unwrap();
    let mut s = song(DESK);
    s.create.project.bpm = 120.0;
    s.create.project.clips = vec![Clip { offset: 8, tempo: 60.0, ..Clip::new(1, 0, 16, Kind::Audio(path)) }];
    s.create.choose(vec![0], Some(0));
    paint_at(&mut s, DESK.0, DESK.1);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.create.list.waves.collect();
    }
    let at = |s: &State| (s.create.project.clips[0].offset, s.create.project.clips[0].len);
    clip(&mut s, Ct::Reverse);
    assert_eq!(at(&s), (40, 16), "steps 8 to 24 are 40 from the end");
    clip(&mut s, Ct::Reverse);
    assert_eq!(at(&s), (8, 16));
    // Pulled past the sound's end, the silence there is left out, and turned back it is the same part again.
    s.create.project.clips[0] = Clip { offset: 48, len: 40, ..s.create.project.clips[0].clone() };
    for want in [(0, 16), (48, 16)] {
        clip(&mut s, Ct::Reverse);
        assert_eq!(at(&s), want);
    }
    s.create.project.clips[0] = Clip { offset: 8, ..s.create.project.clips[0].clone() };
    // Fitted, a sound of 60 beats a minute goes twice as fast at 120.
    clip(&mut s, Ct::Fit);
    assert_eq!(at(&s), (4, 16), "a second in, as before");
    s.create.project.clips[0].speed = 2.0;
    clip(&mut s, Ct::Plain);
    assert_eq!(at(&s), (8, 16));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn copied_clips_find_their_pattern_again_and_stay_out_of_another_project() {
    let mut s = song(DESK);
    let p = &mut s.create.project;
    let add = |p: &mut crate::create::Project, name: &str| {
        p.patterns.push(crate::create::Pattern::new(name.into(), p.channels.len(), 16));
        p.patterns.len() - 1
    };
    let (a, b) = (add(p, "A"), add(p, "B"));
    p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(a)), Clip::new(1, 0, 16, Kind::Pattern(b))];
    p.clips.push(Clip::new(2, 0, 16, Kind::Audio("/t/a.opus".into())));
    p.track_mut(3).fixed = true;
    s.create.choose(vec![0, 1, 2], Some(0));
    s.create_key(Key::Char('c'), CTRL);
    // The first pattern goes, so the second moves up; it is changed as well.
    s.create.project.remove_pattern(a);
    s.create.project.patterns[a].len = 32;
    s.create.project.clips.clear();
    s.create_key(Key::Char('v'), CTRL);
    let p = &s.create.project;
    assert_eq!(
        p.clips.iter().map(|c| &c.kind).collect::<Vec<_>>(),
        [&Kind::Pattern(a), &Kind::Audio("/t/a.opus".into())]
    );
    assert_eq!(p.patterns[a].name, "B");
    s.create_key(Key::Char('v'), CTRL);
    assert!(s.create.project.clips.iter().all(|c| c.track != 3), "never onto a locked track: {:?}", places(&s));
    // Renamed since it was copied, and then changed too, it is still the one.
    s.create.project.clips =
        vec![Clip::new(0, 0, 16, Kind::Pattern(a)), Clip::new(2, 0, 16, Kind::Audio("/t/a.opus".into()))];
    s.create.choose(vec![0, 1], Some(0));
    s.create_key(Key::Char('c'), CTRL);
    for len in [32, 48] {
        (s.create.project.patterns[a].name, s.create.project.patterns[a].len) = ("Chorus".into(), len);
        s.create.project.clips.clear();
        s.create_key(Key::Char('v'), CTRL);
        assert_eq!(s.create.project.clips[0].kind, Kind::Pattern(a), "{len} long");
    }
    // Another project takes the sound, and nothing that is only this one's.
    s.create.launch = true;
    s.create.list.perf.launch(&mut s.create.project, 0, None);
    s.create.put_project(crate::create::Project::default(), None);
    let n = s.create.project.clips.len();
    s.create_key(Key::Char('v'), CTRL);
    let p = &s.create.project;
    assert_eq!((p.clips.len(), &p.clips[n].kind), (n + 1, &Kind::Audio("/t/a.opus".into())));
    assert!(!s.create.launch && s.create.list.perf.last().is_none());
}

#[test]
fn a_box_is_forgotten_once_its_clips_have_moved_and_holds_nothing_when_it_is_too_narrow() {
    let mut s = song(DESK);
    s.create.project.clips = vec![Clip::new(1, 0, 64, Kind::Pattern(0))];
    s.create.list.tool = Tool::Select;
    let draw = |s: &mut State, (from, to): (f32, f32)| {
        s.create.choose(Vec::new(), None);
        paint_at(s, DESK.0, DESK.1);
        let (a, b) = (on(s, from, 3.0, 0.5), on(s, to, 1.0, 0.5));
        drag(s, Cr::Lane, a, b);
        assert_eq!(s.create.clip, Some(0));
    };
    draw(&mut s, (47.6, 16.3));
    assert!(s.create.box_cuts().is_some());
    s.create_key(Key::Right, SHIFT);
    assert!(s.create.box_cuts().is_none(), "moved, it is elsewhere");
    s.create_key(Key::Char('z'), CTRL);
    s.create.list.snap = 1;
    draw(&mut s, (22.0, 17.0));
    assert!(s.create.box_cuts().is_none(), "both its sides are on one bar's line");
    draw(&mut s, (47.0, 17.0));
    assert!(s.create.box_cuts().is_some());
}

#[test]
fn a_slice_turned_round_sounds_as_the_slice_backwards() {
    let dir = std::env::temp_dir().join(format!("create-round-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Rise.wav");
    // Four seconds, louder and louder: how loud it is tells where in the file it is.
    let n = 4 * 44_100;
    let flat: Vec<f32> = (0..n).flat_map(|i| [(i as f32 * 0.2).sin() * 0.8 * i as f32 / n as f32; 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    let mut s = song(DESK);
    s.create.project.bpm = 120.0;
    s.create.project.clips = vec![Clip { offset: 8, ..Clip::new(1, 0, 8, Kind::Audio(path)) }];
    s.create.choose(vec![0], Some(0));
    paint_at(&mut s, DESK.0, DESK.1);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.create.list.waves.collect();
    }
    // The loudness of each tenth of the slice, a second long.
    let loud = |s: &State| -> Vec<f32> {
        let out = crate::create::render::render(&s.create.project, What::Song, 44_100);
        let tenth = |k: usize| out[k * 8_820..(k + 1) * 8_820].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        (0..10).map(tenth).collect()
    };
    let plain = loud(&s);
    assert!(plain.windows(2).all(|w| w[1] > w[0]) && plain[0] > plain[9] * 0.4, "a second of the rise: {plain:?}");
    clip(&mut s, Ct::Reverse);
    let mut back = loud(&s);
    back.reverse();
    assert!(plain.iter().zip(&back).all(|(a, b)| (a - b).abs() < a * 0.05), "{plain:?} for {back:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_line_stays_in_time_as_its_clip_is_pulled_and_goes_with_it_when_stretched() {
    let mut s = song(DESK);
    let param = ParamId::new(1, Slot::Strip, STRIP_PAN);
    let ramp = vec![crate::create::Point::new(0.0, 0.0), crate::create::Point::new(1.0, 1.0)];
    s.create.project.clips.push(Clip::new(1, 16, 32, Kind::Automation { param, points: ramp }));
    paint_at(&mut s, DESK.0, DESK.1);
    // The level at a step of the song.
    let level = |s: &State, step: f32| {
        let c = &s.create.project.clips[1];
        let Kind::Automation { points, .. } = &c.kind else { panic!() };
        crate::create::level_at(points, (step - c.at as f32) / c.len as f32)
    };
    let pull = |s: &mut State, from: f32, to: f32| {
        s.create.choose(vec![0], Some(0));
        paint_at(s, DESK.0, DESK.1);
        let (a, b) = (on(s, from, 1.0, 0.7), on(s, to, 1.0, 0.7));
        drag(s, Cr::Lane, a, b);
    };
    for (from, to, place) in [(47.7, 63.7, (1, 16, 48)), (16.2, 24.2, (1, 24, 40)), (24.2, 8.2, (1, 8, 56))] {
        pull(&mut s, from, to);
        assert_eq!(places(&s)[1], place);
        for (step, want) in [(32.0, 0.5), (40.0, 0.75), (60.0, 1.0)] {
            assert!((level(&s, step) - want).abs() < 0.01, "{place:?}: {} at {step}", level(&s, step));
        }
    }
    assert!((level(&s, 10.0) - 0.25).abs() < 0.01, "level before what was cut off");
    pull(&mut s, 63.7, 39.7);
    assert!((level(&s, 32.0) - 0.5).abs() < 0.01 && places(&s)[1] == (1, 8, 32));
    let mid = level(&s, 24.0);
    s.create.list.stretch = true;
    pull(&mut s, 39.7, 23.7);
    assert!((level(&s, 16.0) - mid).abs() < 0.01, "stretched, its middle is its middle still");
}

#[test]
fn a_knob_automated_from_anywhere_lands_at_the_cursor_and_names_itself() {
    let mut s = song(DESK);
    s.create.cursor = 20;
    let id = ParamId::new(0, Slot::Strip, STRIP_PAN);
    s.create.turned(id);
    pick(&mut s, DESK, Menu::Build, Cr::Song(Sg::Automate));
    assert_eq!((s.create.section, places(&s)[1]), (SONG, (0, 16, 64)), "on the first track with room");
    assert_eq!(s.create.knob_name(id), "Master Pan");
    for c in 0..s.create.project.channels.len() as u16 {
        for id in s.create.knobs_of(c, true) {
            assert!(!s.create.knob_name(id).is_empty() && s.create.project.learned(id).is_some(), "{id:?}");
        }
    }
}

#[test]
fn tracks_are_named_muted_moved_copied_and_deleted() {
    let mut s = song(DESK);
    s.create.project.clips.push(Clip::new(1, 16, 16, Kind::Pattern(0)));
    let track = |s: &mut State, n: u16, t: Tr| {
        let menu = match t {
            Tr::Strip(_) => Menu::TrackStrip(n),
            Tr::Colour(_) => Menu::TrackColour(n),
            _ => Menu::Track(n),
        };
        pick(s, DESK, menu, Cr::Song(Sg::Track(n, t)));
    };
    track(&mut s, 0, Tr::Rename);
    s.type_text("Drums");
    s.key(Key::Enter, Mods::default());
    track(&mut s, 0, Tr::Strip(1));
    track(&mut s, 0, Tr::Solo);
    let t = s.create.project.track(0);
    assert_eq!((t.name.as_str(), t.strip, t.solo), ("Drums", 1, true));
    let light = s.rect_of(Target::Create(Cr::Song(Sg::Light(0)))).unwrap();
    s.create_press(Cr::Song(Sg::Light(0)), (light.x + 4.0, light.y + 4.0));
    assert!(s.create.project.track(0).mute);
    track(&mut s, 0, Tr::Down);
    assert_eq!((s.create.project.track(1).name.as_str(), places(&s)[0].0, places(&s)[1].0), ("Drums", 1, 0));
    track(&mut s, 1, Tr::Clone);
    assert_eq!(places(&s), [(1, 0, 16), (0, 16, 16), (2, 0, 16)]);
    track(&mut s, 1, Tr::Insert);
    assert_eq!(places(&s), [(2, 0, 16), (0, 16, 16), (3, 0, 16)]);
    track(&mut s, 2, Tr::Remove);
    assert_eq!((places(&s), s.create.project.track(2).name.as_str()), (vec![(0, 16, 16), (2, 0, 16)], "Drums"));
}

#[test]
fn tracks_group_fold_grow_and_lock() {
    let mut s = song(DESK);
    s.create.project.clips = (0..4).map(|k| Clip::new(k, 0, 16, Kind::Pattern(0))).collect();
    let track = |s: &mut State, n: u16, t: Tr| {
        let menu = if matches!(t, Tr::Size(_)) { Menu::TrackSize(n) } else { Menu::Track(n) };
        pick(s, DESK, menu, Cr::Song(Sg::Track(n, t)));
    };
    track(&mut s, 1, Tr::Under);
    track(&mut s, 2, Tr::Under);
    let (y3, tall) = s.create.track_box(3);
    let fold = s.rect_of(Target::Create(Cr::Song(Sg::Track(0, Tr::Fold)))).expect("the head has its arrow");
    s.create_press(Cr::Song(Sg::Track(0, Tr::Fold)), (fold.x + 2.0, fold.y + 2.0));
    paint_at(&mut s, DESK.0, DESK.1);
    assert_eq!((s.create.track_box(1).1, s.create.track_box(2).1), (0.0, 0.0), "folded away");
    assert!((s.create.track_box(3).0 - (y3 - 2.0 * tall)).abs() < 1.0, "the next closes up to the head");
    let y = s.create.track_box(3).0 + 0.7 * tall;
    assert_eq!(s.create.clip_at((on(&s, 4.0, 0.0, 0.0).0, y)), Some(3), "what is touched is what is seen");
    assert!(s.rect_of(Target::Create(Cr::Song(Sg::Header(1)))).is_none());
    let light = s.rect_of(Target::Create(Cr::Song(Sg::Light(0)))).unwrap();
    s.create_press(Cr::Song(Sg::Light(0)), (light.x + 4.0, light.y + 4.0));
    assert_eq!((0..4).map(|t| s.create.project.track(t).mute).collect::<Vec<_>>(), [true, true, true, false]);
    track(&mut s, 0, Tr::Fold);
    track(&mut s, 0, Tr::Size(200));
    assert!((s.create.track_box(0).1 - 2.0 * s.create.track_box(1).1).abs() < 0.5, "twice as tall as the rest");
    track(&mut s, 0, Tr::Remove);
    assert!(!s.create.project.track(0).under && s.create.project.track(1).under, "the next track heads the group");
    // Locked, its clips are not to be chosen, moved, cut or erased.
    track(&mut s, 0, Tr::Lock);
    let was = places(&s);
    let (a, b) = (on(&s, 4.0, 0.0, 0.7), on(&s, 20.0, 0.0, 0.7));
    drag(&mut s, Cr::Lane, a, b);
    s.create_key(Key::Char('a'), CTRL);
    assert_eq!((places(&s), s.create.chosen_clips()), (was, vec![1, 2]));
    s.create_key(Key::Up, SHIFT);
    assert_eq!(places(&s)[1].0, 1, "nor is another moved onto it");
}

#[test]
fn a_track_kept_to_its_content_takes_more_of_the_same() {
    let mut s = song(DESK);
    let other = s.create.project.add_pattern();
    s.create.project.clips = vec![Clip { colour: 3, ..Clip::new(0, 0, 8, Kind::Pattern(0)) }];
    s.create.pattern = other;
    pick(&mut s, DESK, Menu::Track(0), Cr::Song(Sg::Track(0, Tr::Content)));
    let at = on(&s, 34.0, 0.0, 0.7);
    s.create_press(Cr::Lane, at);
    s.create_release(Cr::Lane, at);
    let c = &s.create.project.clips[1];
    assert_eq!((c.at, c.len, c.colour, &c.kind), (32, 8, 3, &Kind::Pattern(0)));
}

#[test]
fn a_clip_is_named_apart_from_what_it_plays() {
    let mut s = song(DESK);
    s.create.project.clips.push(Clip::new(0, 16, 16, Kind::Pattern(0)));
    s.create.clip = Some(0);
    clip(&mut s, Ct::Rename);
    s.type_text("Hook");
    s.key(Key::Enter, Mods::default());
    let names: Vec<String> = (0..2).map(|i| s.create.clip_name(i)).collect();
    assert_eq!(names, ["Hook", "Pattern 1"]);
}

#[test]
fn the_ruler_drags_a_loop_its_ends_and_its_markers_and_taps_where_playing_starts() {
    let mut s = song(PHONE);
    let y = s.create.ruler.y + 24.0;
    let x = |s: &State, step: f32| on(s, step, 0.0, 0.0).0 + 1.0;
    let (a, b) = ((x(&s, 17.0), y), (x(&s, 40.0), y));
    drag(&mut s, Cr::Ruler, a, b);
    assert_eq!(s.create.project.looped, Some((16, 48)));
    let (a, b) = ((x(&s, 48.0), y), (x(&s, 64.0), y));
    drag(&mut s, Cr::Ruler, a, b);
    assert_eq!(s.create.project.looped, Some((16, 64)), "its end pulled out");
    let at = (x(&s, 33.0), y);
    drag(&mut s, Cr::Ruler, at, at);
    assert_eq!(s.create.cursor, 32);
    pick(&mut s, PHONE, Menu::Time, Cr::Mark);
    assert_eq!(s.create.project.markers[0].name, "Marker 1");
    pick(&mut s, PHONE, Menu::Marker(0), Cr::Song(Sg::Marker(0, Mk::Rename)));
    s.type_text("Drop");
    s.key(Key::Enter, Mods::default());
    assert_eq!(s.create.project.markers[0].name, "Drop");
    let flag = s.create.ruler.y + 6.0;
    let (a, b) = ((x(&s, 33.0), flag), (x(&s, 65.0), flag));
    drag(&mut s, Cr::Ruler, a, b);
    assert_eq!(s.create.project.markers[0].at, 64, "dragged by its flag");
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(s.create.project.markers[0].at, 32);
}

#[test]
fn the_tempo_lane_takes_points_and_the_metre_changes_at_the_cursor() {
    let mut s = song(DESK);
    let lane = s.create.touch.tempo_lane;
    let at = (on(&s, 16.0, 0.0, 0.0).0, lane.y + lane.h * 0.5);
    let up = (at.0, at.1 - 10.0);
    drag(&mut s, Cr::TempoLane, at, up);
    assert_eq!(s.create.project.tempo, [(16, 177.0)], "put on the beat at 130, dragged up");
    // A tap on it opens its list: the tempo typed, a change with no glide, the point taken away.
    let kept = s.create.history_len();
    drag(&mut s, Cr::TempoLane, up, up);
    assert_eq!((s.create.list.menu, s.create.history_len()), (Some(Menu::Tempo(0)), kept));
    pick(&mut s, DESK, Menu::Tempo(0), Cr::Song(Sg::Type(Typed::Tempo(0))));
    assert_eq!((s.create.typed(), s.create.list.menu), ("177", Some(Menu::Tempo(0))));
    *s.create.typed_mut() = "127.5".into();
    s.create.typed_end(true);
    assert_eq!(s.create.project.tempo, [(16, 127.5)]);
    for _ in 0..2 {
        let i = s.create.project.tempo.len() as u16 - 1;
        pick(&mut s, DESK, Menu::Tempo(i), Cr::Song(Sg::Jump(i)));
        let p = &s.create.project;
        assert_eq!(p.tempo, [(15, p.bpm), (16, 127.5)], "asked twice it is the same");
    }
    for i in [1, 0] {
        pick(&mut s, DESK, Menu::Tempo(i), Cr::Song(Sg::Untempo(i)));
    }
    assert!(s.create.project.tempo.is_empty());
    s.create.cursor = 20;
    pick(&mut s, DESK, Menu::Time, Cr::Metre);
    assert_eq!(s.create.project.metre, [(16, (3, 4))]);
}

#[test]
fn time_goes_in_and_out_and_sections_move_whole() {
    let mut s = song(DESK);
    s.create.project.clips = (0..3).map(|k| Clip::new(k, k as u32 * 16, 16, Kind::Pattern(0))).collect();
    s.create.project.markers.clear();
    for at in [0, 16, 32] {
        s.create.project.toggle_marker(at);
    }
    s.create.cursor = 16;
    pick(&mut s, DESK, Menu::Time, Cr::Song(Sg::Time(Tm::Insert)));
    assert_eq!(places(&s), [(0, 0, 16), (1, 32, 16), (2, 48, 16)], "a bar opened at the cursor");
    s.create_key(Key::Char('z'), CTRL);
    pick(&mut s, DESK, Menu::Marker(2), Cr::Song(Sg::Marker(2, Mk::Earlier)));
    let mut now = places(&s);
    now.sort_unstable();
    assert_eq!(now, [(0, 0, 16), (1, 32, 16), (2, 16, 16)], "the last section before the one in the middle");
    s.create_key(Key::Char('z'), CTRL);
    pick(&mut s, DESK, Menu::Marker(1), Cr::Song(Sg::Marker(1, Mk::Double)));
    assert_eq!(places(&s).iter().filter(|c| c.0 == 1).count(), 2);
    s.create_key(Key::Char('z'), CTRL);
    pick(&mut s, DESK, Menu::Marker(1), Cr::Song(Sg::Marker(1, Mk::Cut)));
    assert_eq!(places(&s), [(0, 0, 16), (2, 16, 16)]);
}

#[test]
fn a_whole_song_or_its_next_section_grows_from_the_pattern() {
    let mut s = song(PHONE);
    pick(&mut s, PHONE, Menu::Build, Cr::AutoArrange);
    assert_eq!(s.create.project.markers.len(), 8);
    s.create_key(Key::Char('z'), CTRL);
    assert_eq!(places(&s).len(), 1, "undo brings the loop back");
    pick(&mut s, PHONE, Menu::Build, Cr::NextSection);
    assert_eq!((places(&s).len(), s.create.project.markers[0].name.as_str()), (2, "Build"));
}

#[test]
fn arrangements_are_picked_copied_named_and_deleted() {
    let mut s = song(DESK);
    let arr = |s: &mut State, a: Cr| pick(s, DESK, Menu::Arrangement, a);
    arr(&mut s, Cr::NewArrangement);
    assert!(s.create.project.clips.is_empty() && s.create.project.markers.is_empty());
    arr(&mut s, Cr::Song(Sg::Arr(Ar::Open(0))));
    arr(&mut s, Cr::Song(Sg::Arr(Ar::Clone)));
    assert_eq!((s.create.project.arrangement, places(&s).len()), (2, 1), "a copy, opened");
    arr(&mut s, Cr::Song(Sg::Arr(Ar::Rename)));
    s.type_text("Radio edit");
    s.key(Key::Enter, Mods::default());
    arr(&mut s, Cr::Song(Sg::Arr(Ar::Open(1))));
    arr(&mut s, Cr::Song(Sg::Arr(Ar::Remove)));
    let names: Vec<_> = s.create.project.arrangements.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Arrangement 1", "Radio edit"]);
    assert_eq!((s.create.project.arrangement, places(&s).len()), (0, 1), "the one before it opens, its clips whole");
}

#[test]
fn a_performance_launches_clips_and_scenes_and_is_written_down() {
    let mut s = song(PHONE);
    s.create.project.clips.push(Clip::new(1, 64, 16, Kind::Pattern(0)));
    s.create.project.toggle_marker(64);
    tap(&mut s, Cr::Launch);
    paint_at(&mut s, PHONE.0, PHONE.1);
    let at = on(&s, 4.0, 0.0, 0.6);
    s.create_press(Cr::Lane, at);
    s.create_release(Cr::Lane, at);
    assert!(s.create.project.clips[0].launched, "a tap launches the clip");
    assert_eq!(s.create.what(), What::Launched);
    let at = (on(&s, 65.0, 0.0, 0.0).0, s.create.ruler.y + 5.0);
    drag(&mut s, Cr::Ruler, at, at);
    let lit: Vec<bool> = s.create.project.clips.iter().map(|c| c.launched).collect();
    assert_eq!(lit, [false, true], "a marker launches its section");
    s.create.list.perf.tick(&mut s.create.project, 24.0);
    pick(&mut s, PHONE, Menu::Launch, Cr::Song(Sg::WriteTake));
    assert!(!s.create.launch && s.create.project.arrangement == 1);
    assert_eq!(places(&s), [(1, 0, 16), (1, 16, 8)], "what was heard, up to where it stopped");
}

/// The song section with the studio really playing, its sound taken by hand.
fn heard(p: crate::create::Project, launch: bool, song: bool) -> (State, Box<dyn djsugar_engine::Voice>) {
    let mut s = State::new(None, |_| None, None, 48_000);
    s.view = View::Create;
    let c = &mut s.create;
    (c.project, c.section, c.launch, c.song) = (p, SONG, launch, song);
    let (live, voice) = Live::start(&c.project, c.what(), 48_000.0);
    c.live = Some(live);
    (s, voice)
}

/// `n` frames of what plays, left side.
fn listen(v: &mut dyn djsugar_engine::Voice, n: usize) -> Vec<f32> {
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    v.render(&mut l, &mut r);
    l
}

#[test]
fn a_clip_launched_late_in_a_bar_sounds_on_the_next_one_to_the_sample() {
    let mut p = crate::create::template(0);
    p.patterns[0].steps[0][0] = 127;
    let quiet = p.add_pattern();
    p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(quiet)), Clip::new(1, 0, 16, Kind::Pattern(0))];
    let (mut s, mut v) = heard(p, true, false);
    s.with_create(|c, s| c.launch_clip(s, 0));
    // The first launch plays; without a sound card the button says so, so it is set off by hand.
    let live = s.create.live.as_mut().unwrap();
    live.sync(&s.create.project, What::Launched);
    live.play();
    let mut out = listen(&mut *v, 60_000);
    s.with_create(|c, s| c.launch_clip(s, 1));
    paint_at(&mut s, PHONE.0, PHONE.1);
    out.extend(listen(&mut *v, 60_000));
    let bar = (16.0 * s.create.project.seconds_per_step() * 48_000.0) as usize;
    let first = out.iter().position(|x| x.abs() > 1e-3).expect("the kick is heard");
    assert!(first >= bar && first < bar + 480, "on the bar at {bar}: {first}");
}

#[test]
fn a_tap_on_the_ruler_carries_the_song_there_while_it_plays() {
    let mut p = crate::create::Project::default();
    p.clips[0].len = 128;
    let (mut s, mut v) = heard(p, false, true);
    s.create.live.as_ref().unwrap().play();
    listen(&mut *v, 4_800);
    s.with_create(|c, s| c.go(s, 64));
    listen(&mut *v, 4_800);
    paint_at(&mut s, PHONE.0, PHONE.1);
    let at = s.create.playhead().expect("it plays on");
    assert!((64.0..66.0).contains(&at), "from there: {at}");
    // Past the screen's side the view goes with it.
    let g = s.create.lanes;
    assert!((g.x0..g.x0 + g.r.w / g.px).contains(&at), "{} to {at}", g.x0);
    // And under the piano roll, with the roll the view in hand.
    s.create.stand_for_test(1, PIANO);
    paint_at(&mut s, DESK.0, DESK.1);
    s.create.song_x = 0.0;
    paint_at(&mut s, DESK.0, DESK.1);
    s.with_create(|c, s| c.go(s, 120));
    listen(&mut *v, 9_600);
    paint_at(&mut s, DESK.0, DESK.1);
    paint_at(&mut s, DESK.0, DESK.1);
    let (at, g) = (s.create.playhead().unwrap(), s.create.lanes);
    assert!((g.x0..g.x0 + g.r.w / g.px).contains(&at), "{} to {at}", g.x0);
}

#[test]
fn a_knob_turned_while_the_song_plays_is_written_as_a_line() {
    let mut p = crate::create::Project::default();
    p.clips[0].len = 64;
    let (mut s, mut v) = heard(p, false, true);
    s.create.recording = true;
    s.create.live.as_ref().unwrap().play();
    let id = ParamId::new(1, Slot::Strip, STRIP_PAN);
    listen(&mut *v, 24_000);
    s.create.turned(id);
    for k in 0..20 {
        s.create.project.set_learned(id, 0.5 + k as f32 * 0.02);
        paint_at(&mut s, PHONE.0, PHONE.1);
        listen(&mut *v, 4_800);
    }
    s.create.live.as_ref().unwrap().stop();
    listen(&mut *v, 512);
    paint_at(&mut s, PHONE.0, PHONE.1);
    let c = s.create.project.clips.last().unwrap().clone();
    let Kind::Automation { param, points } = &c.kind else { panic!("{:?}", c.kind) };
    assert_eq!((*param, c.at, c.len % 16), (id, 0, 0), "over whole bars");
    assert!((2..6).contains(&points.len()), "a straight turn is a few points: {points:?}");
    let last = points.last().unwrap();
    assert!((last.level - 0.88).abs() < 0.02 && last.at * c.len as f32 > 16.0, "{points:?}");
}

#[test]
fn chosen_clips_bounce_to_audio_in_their_place() {
    let mut p = crate::create::Project::default();
    p.clips.push(Clip::new(1, 16, 16, Kind::Pattern(0)));
    let dir = std::env::temp_dir().join(format!("create-bounce-{}", std::process::id()));
    let (path, gain) = playlist_do::render_bounce(&p, None, (0, 32), &dir, "Kick").unwrap();
    assert!(gain >= 1.0);
    let got = sugar_decode::file(&path).unwrap();
    let want = 32.0 * p.seconds_per_step();
    assert!((got.frames.len() as f64 / f64::from(got.rate) - want).abs() < 0.01, "as long as the clips");
    assert!(got.frames.iter().any(|f| f[0].abs() > 0.05));
    let mut s = song(DESK);
    s.create.project = p;
    let made = Clip::new(0, 0, 32, Kind::Audio(PathBuf::new()));
    s.create.list.bounce = Some((
        Arc::new(Mutex::new(Some(Ok((path.clone(), gain))))),
        s.create.project.clips[..2].to_vec(),
        made,
        s.create.arrangement_open(),
    ));
    paint_at(&mut s, DESK.0, DESK.1);
    let c = &s.create.project.clips;
    assert!(c[0].mute && c[1].mute && c[2].kind == Kind::Audio(path), "the clips it was made from stay, muted");
    assert_eq!((c[2].track, c[2].at, c[2].len), (2, 0, 32));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn two_fingers_the_wheel_and_the_overview_zoom_and_move_the_song() {
    let mut s = song(DESK);
    let g = s.create.lanes;
    let (y, clips, px) = (g.r.y + g.row * 2.5, places(&s).len(), s.create.song_px);
    s.pointer_down(1, g.r.x + 300.0, y);
    s.pointer_down(2, g.r.x + 400.0, y);
    assert_eq!(places(&s).len(), clips, "the first finger's clip is taken back");
    s.pointer_move(2, g.r.x + 500.0, y);
    assert!((s.create.song_px - px * 2.0).abs() < 1e-3, "twice the gap, twice the zoom");
    s.pointer_move(1, g.r.x + 350.0, y);
    s.pointer_move(2, g.r.x + 550.0, y);
    let under = 450.0 / s.create.song_px + s.create.song_x;
    assert!((under - (350.0 / px + g.x0)).abs() < 0.01, "the song moves with the fingers: {under}");
    s.pointer_up(2, y);
    s.pointer_up(1, y);
    assert_eq!(places(&s).len(), clips);
    // One finger over the other: the tracks grow.
    s.pointer_down(1, g.r.x + 300.0, y);
    s.pointer_down(2, g.r.x + 300.0, y + 60.0);
    s.pointer_move(2, g.r.x + 300.0, y + 90.0);
    assert!((s.create.list.row - 72.0).abs() < 0.1, "{}", s.create.list.row);
    s.pointer_up(2, y);
    s.pointer_up(1, y);
    paint_at(&mut s, DESK.0, DESK.1);
    let g = s.create.lanes;
    let x = g.r.x + 200.0;
    let before = g.step_at(x);
    s.wheel_mods = CTRL;
    s.create_wheel(x, y, 1.0);
    let after = 200.0 / s.create.song_px + s.create.song_x;
    assert!((after - before).abs() < 0.01 && s.create.song_px > g.px, "zoomed about the pointer");
    s.wheel_mods = Mods::default();
    s.create.project.clips.push(Clip::new(0, 1600, 16, Kind::Pattern(0)));
    pick(&mut s, DESK, Menu::Look, Cr::Song(Sg::Look(Lk::Fit)));
    let g = s.create.lanes;
    assert!(g.x0 == 0.0 && g.step_at(g.r.x + g.r.w) >= 1616.0, "the whole song is on the screen");
    pick(&mut s, DESK, Menu::Look, Cr::Song(Sg::Look(Lk::In)));
    let o = s.rect_of(Target::Create(Cr::Song(Sg::Overview))).expect("the overview");
    let at = (o.x + o.w - 2.0, o.y + 5.0);
    drag(&mut s, Cr::Song(Sg::Overview), at, at);
    paint_at(&mut s, DESK.0, DESK.1);
    let g = s.create.lanes;
    assert!(g.x0 > 400.0, "a touch on the overview goes there: {}", g.x0);
}

#[test]
fn a_drag_says_what_it_comes_to() {
    let mut s = song(DESK);
    s.create.project.tempo = vec![(32, 128.0)];
    let say = |s: &mut State, t: Cr, a: (f32, f32), b: (f32, f32)| {
        s.create_press(t, a);
        s.create_drag(t, b.0, b.1);
        paint_at(s, DESK.0, DESK.1);
        let said = s.create.hold_words();
        s.create_release(t, b);
        said.unwrap_or_default()
    };
    let (a, b) = (on(&s, 4.0, 0.0, 0.7), on(&s, 24.0, 0.0, 0.7));
    assert_eq!(say(&mut s, Cr::Lane, a, b), "Bar 2.2");
    let (a, b) = (on(&s, 35.7, 0.0, 0.7), on(&s, 51.7, 0.0, 0.7));
    assert_eq!(say(&mut s, Cr::Lane, a, b), "2 bars");
    let (a, b) = (on(&s, 51.7, 0.0, 0.7), on(&s, 44.7, 0.0, 0.7));
    assert_eq!(say(&mut s, Cr::Lane, a, b), "6 beats", "to the beat nearest");
    let y = s.create.ruler.y + 26.0;
    let (a, b) = ((on(&s, 65.0, 0.0, 0.0).0, y), (on(&s, 90.0, 0.0, 0.0).0, y));
    assert_eq!(say(&mut s, Cr::Ruler, a, b), "Bar 5, 2 bars");
    let lane = s.create.touch.tempo_lane;
    let at = on(&s, 32.0, 0.0, 0.0).0;
    let said = say(&mut s, Cr::TempoLane, (at, lane.y + 14.0), (at, lane.y + 14.0 - 6.0));
    assert!(said.ends_with(" BPM, bar 3") && !said.starts_with("128"), "{said}");
    // A point says its value in the knob's own unit, and is caught by the grid.
    let id = ParamId::new(1, Slot::Strip, STRIP_PAN);
    s.with_create(|c, s| c.automate(s, id));
    paint_at(&mut s, DESK.0, DESK.1);
    let i = s.create.clip.unwrap();
    if let Kind::Automation { points, .. } = &mut s.create.project.clips[i].kind {
        points.insert(1, crate::create::Point::new(0.5, 0.5));
    }
    let c = s.create.project.clips[i].clone();
    let row = c.track as f32;
    let mid = {
        let (y, h) = s.create.track_box(c.track);
        let b = playlist_draw::inside(Rect::new(0.0, y + 2.0, 1.0, h - 5.0));
        (b.y + b.h * 0.5, b.h)
    };
    let half = c.len as f32 * 0.5;
    let from = (on(&s, c.at as f32 + half, row, 0.0).0, mid.0);
    let to = (on(&s, c.at as f32 + half + 8.4, row, 0.0).0, mid.0 - mid.1 * 0.25);
    assert_eq!(say(&mut s, Cr::Lane, from, to), "50%");
    let Kind::Automation { points, .. } = &s.create.project.clips[i].kind else { panic!() };
    assert_eq!(points[1].at, (half + 8.0) / c.len as f32, "on the beat it came near");
}

#[test]
fn a_held_clip_scrolls_down_the_tracks_at_the_foot() {
    let mut s = song(PHONE);
    let (a, g) = (on(&s, 4.0, 0.0, 0.7), s.create.lanes.r);
    s.create.project.clips.push(Clip::new(30, 0, 16, Kind::Pattern(0)));
    s.create_press(Cr::Lane, a);
    s.create_drag(Cr::Lane, a.0, g.y + g.h - 3.0);
    let was = places(&s)[0].0;
    for _ in 0..60 {
        paint_at(&mut s, PHONE.0, PHONE.1);
    }
    assert!(places(&s)[0].0 > was + 2, "track {} from {was}", places(&s)[0].0);
    s.create_release(Cr::Lane, (a.0, g.y + g.h - 3.0));
}

#[test]
fn a_held_clip_scrolls_the_song_at_its_side() {
    let mut s = song(PHONE);
    let (a, g) = (on(&s, 4.0, 0.0, 0.7), s.create.lanes.r);
    s.create_press(Cr::Lane, a);
    s.create_drag(Cr::Lane, g.x + g.w - 4.0, a.1);
    let was = places(&s)[0].1;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        paint_at(&mut s, PHONE.0, PHONE.1);
    }
    assert!(s.create.song_x > 1.0 && places(&s)[0].1 > was, "it goes on moving: {}", places(&s)[0].1);
    s.create_release(Cr::Lane, (g.x + g.w - 4.0, a.1));
    let x = s.create.song_x;
    paint_at(&mut s, PHONE.0, PHONE.1);
    assert_eq!(s.create.song_x, x);
}

/// A song as big as they come, zoomed right out, in and with every clip an audio file: each frame well inside one's
/// time.
#[test]
fn a_big_song_scrolls_fast_at_every_zoom() {
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("create-scroll-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wav");
    let flat: Vec<f32> = (0..44_100 * 8).flat_map(|i| [(i as f32 * 0.02).sin() * 0.7; 2]).collect();
    std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    let mut s = song(DESK);
    let kind = |i: u32| match i % 4 {
        0 | 1 => Kind::Pattern(0),
        2 => Kind::Audio(path.clone()),
        _ => {
            Kind::Automation { param: ParamId::new(0, Slot::Strip, STRIP_PAN), points: playlist_auto::shape(4, 16, 2) }
        }
    };
    s.create.project.clips = (0..4000u32).map(|i| Clip::new((i % 20) as usize, (i / 20) * 16, 16, kind(i))).collect();
    paint_at(&mut s, DESK.0, DESK.1);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.create.list.waves.collect();
    }
    let mut p = paint_at(&mut s, DESK.0, DESK.1);
    let budget = if cfg!(debug_assertions) { 40.0 } else { 8.0 };
    for px in [0.35, 2.0, 8.0, 40.0] {
        s.create.song_px = px;
        let ms = (0..5)
            .map(|_| {
                let t = djsugar_engine::thread_cpu_ns();
                let wall = std::time::Instant::now();
                for f in 0..10 {
                    s.create_wheel(800.0, 700.0, if f % 2 == 0 { -40.0 } else { 20.0 });
                    p.begin(2.0);
                    crate::sugar::paint(&mut p, &mut s, DESK.0, DESK.1);
                }
                let cpu = djsugar_engine::thread_cpu_ns().zip(t).map(|(b, a)| (b - a) as f64 / 1e6);
                cpu.unwrap_or(wall.elapsed().as_secs_f64() * 1e3) / 10.0
            })
            .fold(f64::INFINITY, f64::min);
        eprintln!("song of 4000 clips at {px} points a step: {ms:.2} ms a frame");
        assert!(ms < budget, "{ms:.1} ms a frame at {px}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// What an edit costs while the studio plays: a big song built for the engine and handed to it.
#[test]
fn an_edit_of_a_big_song_reaches_the_studio_within_a_frame() {
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        return;
    }
    let mut p = crate::create::Project::default();
    for _ in 0..12 {
        p.add_channel("Lead", Sound::Synth { wave: 0, attack: 4, release: 80, glide: 0 });
    }
    for k in 0..24 {
        let n = if k == 0 { 0 } else { p.add_pattern() };
        for c in 0..p.channels.len() {
            p.patterns[n].notes[c] = (0..32).map(|i| Note::new(i * STEP, STEP, 40 + (i % 36) as u8, 100)).collect();
        }
    }
    p.clips =
        (0..600u32).map(|i| Clip::new((i % 12) as usize, i / 12 * 16, 16, Kind::Pattern(i as usize % 24))).collect();
    let (mut live, mut voice) = Live::start(&p, What::Song, 48_000.0);
    live.play();
    listen(&mut *voice, 512);
    let ms = (0..8)
        .map(|k| {
            p.clips[5].at = 16 * k;
            let t = djsugar_engine::thread_cpu_ns();
            let wall = std::time::Instant::now();
            live.sync(&p, What::Song);
            let cpu = djsugar_engine::thread_cpu_ns().zip(t).map(|(b, a)| (b - a) as f64 / 1e6);
            listen(&mut *voice, 512);
            cpu.unwrap_or(wall.elapsed().as_secs_f64() * 1e3)
        })
        .fold(f64::INFINITY, f64::min);
    eprintln!("an edit of 600 clips, 24 patterns, 17 channels: {ms:.2} ms");
    assert!(ms < if cfg!(debug_assertions) { 60.0 } else { 8.0 }, "{ms:.1} ms");
}

#[test]
fn an_upright_phone_opens_on_four_bars_and_keeps_the_zoom_given_it() {
    let bars = |s: &State| s.create.lanes.r.w / s.create.lanes.px / 16.0;
    let mut s = song((412.0, 915.0));
    assert!((4.0..5.0).contains(&bars(&s)), "{} bars", bars(&s));
    s.create.song_px = 20.0;
    paint_at(&mut s, 412.0, 915.0);
    assert_eq!(s.create.lanes.px, 20.0);
    assert!(bars(&song(PHONE)) > 4.0);
}

#[test]
fn a_finger_moves_the_song_while_launching_and_a_tap_launches() {
    let mut s = song(PHONE);
    s.create.project.clips = (0..12).map(|k| Clip::new(k % 3, k as u32 * 16, 16, Kind::Pattern(0))).collect();
    s.create.launch_mode();
    paint_at(&mut s, PHONE.0, PHONE.1);
    let launched = |s: &State| s.create.project.clips.iter().filter(|c| c.launched).count();
    let at = on(&s, 4.0, 0.0, 0.5);
    s.pointer_down(1, at.0, at.1);
    assert_eq!(launched(&s), 0, "not before it is known to be a tap");
    for k in 1..=8 {
        s.pointer_move(1, at.0 - 20.0 * k as f32, at.1);
    }
    s.pointer_up(1, at.1);
    assert!(s.create.song_x > 1.0 && launched(&s) == 0, "dragged, the song moved: {}", s.create.song_x);
    (s.create.song_x, s.create.list.pan) = (0.0, Default::default());
    paint_at(&mut s, PHONE.0, PHONE.1);
    s.pointer_down(1, at.0, at.1);
    s.pointer_up(1, at.1);
    assert!(s.create.project.clips[0].launched && launched(&s) == 1, "tapped, it is launched");
    // Waiting for nothing, a launch comes with the touch.
    s.create.list.perf.sync = super::playlist_perf::SYNC.iter().position(|x| x.0 == "At once").unwrap();
    paint_at(&mut s, PHONE.0, PHONE.1);
    let next = on(&s, 20.0, 1.0, 0.5);
    s.pointer_down(1, next.0, next.1);
    assert!(s.create.project.clips[1].launched);
    s.pointer_up(1, next.1);
}

/// A tune of `secs` in a file of its own, and it read by the song: heard as `heard`.
fn read_tune(s: &mut State, name: &str, secs: usize) -> PathBuf {
    let path = std::env::temp_dir().join(format!("create-{name}-{}.wav", std::process::id()));
    std::fs::write(&path, crate::sounds::wav(2, 8_000, &vec![0.1; secs * 8_000 * 2])).unwrap();
    s.create.list.waves.heard(&path);
    let from = std::time::Instant::now();
    while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.create.list.waves.collect();
    }
    path
}

#[test]
fn work_that_ends_under_a_finger_waits_and_lands_where_it_was_asked_for() {
    let mut s = song(DESK);
    let audio = |t, at| Clip::new(t, at, 16, Kind::Audio("/t/song.wav".into()));
    s.create.project.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(0)), audio(1, 0), audio(1, 32)];
    paint_at(&mut s, DESK.0, DESK.1);
    let made = Clip::new(0, 0, 16, Kind::Audio(PathBuf::new()));
    let from = vec![s.create.project.clips[0].clone()];
    // Another clip under the mouse as it is done.
    let (a, b) = (on(&s, 4.0, 1.0, 0.7), on(&s, 20.0, 1.0, 0.7));
    s.create_press(Cr::Lane, a);
    s.create_drag(Cr::Lane, b.0, b.1);
    s.create.list.bounce =
        Some((Arc::new(Mutex::new(Some(Ok(("/t/made.flac".into(), 1.0))))), from, made, s.create.arrangement_open()));
    paint_at(&mut s, DESK.0, DESK.1);
    let l = &s.create.list;
    assert!(l.bounce.is_some(), "it waits: {:?} {:?}", l.hold, places(&s));
    assert_eq!(places(&s).len(), 3);
    s.create_drag(Cr::Lane, b.0, b.1);
    s.create_release(Cr::Lane, b);
    // Another arrangement opened meanwhile: the sound goes to the one it was made from.
    s.create.project.add_arrangement();
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(s.create.list.bounce.is_none() && s.create.project.clips.is_empty());
    s.create.project.open_arrangement(0);
    let c = &s.create.project.clips;
    assert_eq!((c.len(), c[0].mute, c[1].at, &c[3].kind), (4, true, 16, &Kind::Audio("/t/made.flac".into())));
    // Of two alike, the one its stems were asked of.
    let stems = vec![("song - Drums".to_owned(), PathBuf::from("/t/d.wav"))];
    let of = s.create.project.clips[2].clone();
    s.create.list.stems = Some(("song".into(), Arc::new(Mutex::new(Some(Ok(stems)))), of, s.create.arrangement_open()));
    paint_at(&mut s, DESK.0, DESK.1);
    let c = &s.create.project.clips;
    assert!(c.iter().any(|c| c.at == 16 && c.kind == Kind::Audio("/t/song.wav".into())), "the other stays");
    assert_eq!(c.last().map(|c| (c.at, c.kind.clone())), Some((32, Kind::Audio("/t/d.wav".into()))));
}

#[test]
fn a_clip_deleted_or_undone_under_the_mouse_is_let_go_of() {
    let mut s = song(DESK);
    let param = ParamId::new(1, Slot::Strip, STRIP_PAN);
    let points = [0.0, 0.5, 1.0].map(|at| crate::create::Point::new(at, 0.5)).to_vec();
    s.create.project.clips.push(Clip::new(1, 0, 32, Kind::Automation { param, points }));
    s.create.choose(vec![1], Some(1));
    paint_at(&mut s, DESK.0, DESK.1);
    let at = on(&s, 9.0, 1.0, 0.8);
    s.create_press(Cr::Lane, at);
    s.create_key(Key::Delete, Mods::default());
    s.create_drag(Cr::Lane, at.0 + 60.0, at.1 - 8.0);
    s.create_release(Cr::Lane, at);
    assert_eq!(places(&s).len(), 1);
}

#[test]
fn a_locked_track_keeps_its_clips_from_lists_and_keys() {
    let mut s = song(DESK);
    let at = on(&s, 4.0, 0.0, 0.7);
    s.create.choose(vec![0], Some(0));
    pick(&mut s, DESK, Menu::Track(0), Cr::Song(Sg::Track(0, Tr::Lock)));
    assert_eq!(s.create.clip, None, "locked, it is chosen no more");
    let was = places(&s);
    s.create_hold(Cr::Lane, at);
    assert_eq!((s.create.list.menu, s.create.clip), (None, None));
    s.create_key(Key::Delete, Mods::default());
    s.create_key(Key::Right, SHIFT);
    assert_eq!(places(&s), was);
}

#[test]
fn bars_are_the_metres_own_wherever_time_is_changed() {
    let mut s = song(DESK);
    let p = &mut s.create.project;
    p.metre = vec![(32, (3, 4))];
    p.clips = vec![Clip::new(0, 0, 80, Kind::Pattern(0)), Clip::new(1, 44, 12, Kind::Pattern(0))];
    p.toggle_marker(32);
    s.create.cursor = 32;
    paint_at(&mut s, DESK.0, DESK.1);
    let y = s.create.ruler.y + 25.0;
    let (a, b) = ((on(&s, 33.0, 0.0, 0.0).0, y), (on(&s, 50.0, 0.0, 0.0).0, y));
    drag(&mut s, Cr::Ruler, a, b);
    assert_eq!(s.create.project.looped, Some((32, 56)), "two bars of three");
    drag(&mut s, Cr::Ruler, b, a);
    assert_eq!(s.create.project.looped, Some((32, 56)), "either way");
    s.create.project.looped = None;
    pick(&mut s, DESK, Menu::Time, Cr::Song(Sg::Time(Tm::Delete)));
    assert_eq!(places(&s).iter().find(|c| c.0 == 1), Some(&(1, 32, 12)), "a bar of three is taken out");
}

#[test]
fn a_loop_put_down_again_is_fitted_like_the_first_and_one_with_no_tempo_is_cut_as_it_plays() {
    let mut s = song(DESK);
    s.create.project.bpm = 120.0;
    // Eight seconds of one level: no tempo is heard in it.
    let pad = read_tune(&mut s, "pad", 8);
    s.create.project.clips = vec![Clip { fit: true, ..Clip::new(1, 0, 32, Kind::Audio(pad.clone())) }];
    s.create.choose(vec![0], Some(0));
    clip(&mut s, Ct::Split);
    let c = &s.create.project.clips;
    assert_eq!((c.len(), c[0].len, c[1].len, c[1].offset), (2, 16, 16, 16));
    assert_eq!((c[0].tempo, c[1].tempo), (60.0, 60.0), "eight seconds over 32 steps: both halves twice as fast");
    // As if a tempo had been heard in it.
    s.create.list.waves.tell(&pad, (Some(100.0), None));
    for n in [3, 4] {
        s.with_create(|c, s| c.audio_at_cursor(s, "Pad", pad.clone()));
        let c = s.create.project.clips.last().unwrap();
        assert_eq!((s.create.project.clips.len(), c.fit, c.tempo), (n, true, 100.0));
    }
    let _ = std::fs::remove_file(pad);
}

#[test]
fn a_line_drawn_quickly_replaces_all_it_goes_over() {
    let mut s = song(DESK);
    let param = ParamId::new(1, Slot::Strip, STRIP_PAN);
    let line = Kind::Automation { param, points: playlist_auto::shape(4, 64, 8) };
    s.create.project.clips.push(Clip::new(1, 0, 64, line));
    s.create.choose(vec![1], Some(1));
    s.create.song_px = 20.0;
    paint_at(&mut s, DESK.0, DESK.1);
    // Pressed between a point and a handle, then far along in one move.
    let (a, z) = (on(&s, 9.0, 1.0, 0.9), on(&s, 50.0, 1.0, 0.9));
    s.create_press(Cr::Lane, a);
    assert!(matches!(s.create.list.hold, Some(playlist::Hold::Draw(1))), "{:?}", s.create.list.hold);
    s.create_drag(Cr::Lane, z.0, a.1);
    s.create_release(Cr::Lane, z);
    let Kind::Automation { points, .. } = &s.create.project.clips[1].kind else { panic!() };
    let (from, to) = (9.0 / 64.0 + 0.01, 50.0 / 64.0 - 0.01);
    assert!(points.len() > 5 && !points.iter().any(|q| q.at > from && q.at < to), "{points:?}");
}

#[test]
fn a_moved_pattern_undone_while_launched_is_still_the_one_that_plays() {
    let mut s = song(DESK);
    let p = &mut s.create.project;
    let n = p.add_pattern();
    (p.patterns[n].name, p.patterns[0].name) = ("Break".into(), "Beat".into());
    p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(n))];
    s.create.launch_mode();
    s.create.list.perf.launch(&mut s.create.project, 0, None);
    s.create.section = RACK;
    s.create.pattern = n;
    s.create.edit();
    s.create.project.move_pattern(n, 0);
    s.create.list.perf.renumber(|k| Some(crate::create::rack::carried(k, n, 0)));
    s.create.section = SONG;
    let plays = |s: &State| {
        let p = &s.create.project;
        assert!(!p.stage.is_empty() && p.clips[0].launched);
        p.stage.iter().all(|c| matches!(c.kind, Kind::Pattern(k) if p.patterns[k].name == "Break"))
    };
    assert!(plays(&s));
    s.create_key(Key::Char('z'), CTRL);
    assert!(plays(&s), "undone");
    s.create.list.perf.tick(&mut s.create.project, 900.0);
    assert!(plays(&s), "and as it is laid on");
    s.create_key(Key::Char('y'), CTRL);
    assert!(plays(&s), "done again");
}

#[test]
fn a_copy_is_told_from_what_it_was_copied_from_and_a_cut_pins_only_what_it_cuts() {
    let mut s = song(DESK);
    let p = &mut s.create.project;
    p.patterns[0].name = "A".into();
    let n = p.clone_pattern(0);
    p.patterns[n].name = "A copy".into();
    p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(n))];
    s.create.choose(vec![0], Some(0));
    s.create_key(Key::Char('c'), CTRL);
    s.create.project.move_pattern(n, 0);
    s.create.project.clips.clear();
    s.create_key(Key::Char('v'), CTRL);
    let Kind::Pattern(k) = s.create.project.clips[0].kind else { panic!() };
    assert_eq!(s.create.project.patterns[k].name, "A copy");
    let pad = read_tune(&mut s, "pads", 8);
    let fill = |t| Clip { fit: true, ..Clip::new(t, 0, 32, Kind::Audio(pad.clone())) };
    s.create.project.clips = vec![fill(1), fill(2)];
    s.create.choose(vec![0], Some(0));
    clip(&mut s, Ct::Split);
    let tempos: Vec<f32> = s.create.project.clips.iter().map(|c| c.tempo).collect();
    assert_eq!(tempos, [60.0, 0.0, 60.0], "the other goes on filling its clip");
    let _ = std::fs::remove_file(pad);
}

#[test]
fn a_bounce_finds_its_arrangement_whatever_is_deleted_renamed_and_undone_meanwhile() {
    // Of A and B, alike in name and clips, for B: A deleted; A deleted and undone; B deleted and undone; B deleted,
    // with a new one made after it.
    for (deleted, undone, there) in [(0, false, true), (0, true, true), (1, true, true), (1, false, false)] {
        let mut s = song(DESK);
        let p = &mut s.create.project;
        p.add_arrangement();
        p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(0))];
        p.arrangements[1].name = p.arrangements[0].name.clone();
        let (of, id) = (p.clips.clone(), s.create.arrangement_open());
        let made = Clip::new(0, 0, 16, Kind::Audio(PathBuf::new()));
        let done = Arc::new(Mutex::new(None));
        s.create.list.bounce = Some((done.clone(), of, made, id));
        // Moved meanwhile: it is no longer as it was where it is, but its twin is.
        s.create.project.clips[0].gain = 0.5;
        s.create.project.open_arrangement(deleted);
        pick(&mut s, DESK, Menu::Arrangement, Cr::Song(Sg::Arr(Ar::Remove)));
        if undone {
            s.create_key(Key::Char('z'), CTRL);
        } else if deleted == 1 {
            s.create.project.add_arrangement();
        }
        *done.lock().unwrap() = Some(Ok(("/t/made.flac".into(), 1.0)));
        paint_at(&mut s, DESK.0, DESK.1);
        let c = &s.create;
        let has = |c: &Clip| c.kind == Kind::Audio("/t/made.flac".into());
        let at = (0..c.project.arrangements.len()).find(|&n| c.clips_in(n).iter().any(has));
        assert_eq!(
            at.map(|n| c.project.arrangements[n].id),
            there.then_some(id.1),
            "{deleted} deleted, undone: {undone}"
        );
    }
}

#[test]
fn arrangements_keep_their_numbers_in_a_file_and_old_files_get_them() {
    let mut p = crate::create::Project::default();
    p.add_arrangement();
    p.add_arrangement();
    p.open_arrangement(1);
    let ids = |p: &crate::create::Project| p.arrangements.iter().map(|a| a.id).collect::<Vec<_>>();
    let mut json = p.to_json();
    let back = crate::create::Project::from_json(&json).unwrap();
    assert!(back == p && ids(&back) == ids(&p));
    for a in json["arrangements"].as_array_mut().unwrap() {
        a.as_object_mut().unwrap().remove("id");
    }
    assert_eq!(ids(&crate::create::Project::from_json(&json).unwrap()), [0, 1, 2]);
    // A number that came with a file is not given again once its arrangement is deleted.
    let next = ids(&p).into_iter().max().unwrap() + 1;
    for (n, a) in json["arrangements"].as_array_mut().unwrap().iter_mut().enumerate() {
        a["id"] = if n == 2 { next.into() } else { n.into() };
    }
    let mut p = crate::create::Project::from_json(&json).unwrap();
    p.arrangements.truncate(2);
    p.add_arrangement();
    assert!(p.arrangements[2].id > next, "{:?}", ids(&p));
    // Undone past the opening of its song, a bounce is not for the song before.
    let mut s = song(DESK);
    s.create.put_project(crate::create::Project { bpm: 99.0, ..Default::default() }, None);
    let made = Clip::new(0, 0, 16, Kind::Audio(PathBuf::new()));
    let done = Arc::new(Mutex::new(None));
    s.create.list.bounce = Some((done.clone(), Vec::new(), made, s.create.arrangement_open()));
    s.create_key(Key::Char('z'), CTRL);
    assert_ne!(s.create.project.bpm, 99.0, "the song before is open again");
    *done.lock().unwrap() = Some(Ok(("/t/made.flac".into(), 1.0)));
    let was = places(&s);
    paint_at(&mut s, DESK.0, DESK.1);
    assert!(s.create.list.bounce.is_none() && places(&s) == was);
}

#[test]
fn a_renamed_pattern_plays_on_through_a_jump_in_the_history() {
    let mut s = song(DESK);
    let p = &mut s.create.project;
    let n = p.add_pattern();
    p.patterns[n].steps[0][3] = 90;
    p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(n))];
    s.create.launch_mode();
    s.create.edit();
    s.create.project.patterns[n].name = "Hook".into();
    s.create.edit();
    s.create.project.add_pattern();
    s.create.list.perf.launch(&mut s.create.project, 0, None);
    let was = s.create.launched_patterns();
    s.create.history.jump(0, &mut s.create.project);
    s.create.patterns_went(was);
    s.create.list.perf.relight(&mut s.create.project);
    let p = &s.create.project;
    assert!(!p.stage.is_empty() && p.stage.iter().all(|c| c.kind == Kind::Pattern(n)) && p.clips[0].launched);
}

/// Long presses, second fingers and launching anywhere on the page, in any order: nothing stays held once the fingers
/// are up, what is chosen is there, and undo goes back to the song it was.
#[test]
fn fingers_held_joined_and_launching_leave_nothing_behind() {
    let mut seed = 0x51f1_5e1fu32;
    let mut roll = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 4) % n
    };
    let long = std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64);
    for (w, h) in [PHONE, (412.0, 915.0), DESK] {
        let mut s = song((w, h));
        let audio = Clip {
            takes: vec!["/t/a.wav".into(), "/t/b.wav".into()],
            ..Clip::new(1, 8, 24, Kind::Audio("/t/a.wav".into()))
        };
        let param = ParamId::new(0, Slot::Strip, STRIP_GAIN);
        let line = Kind::Automation { param, points: playlist_auto::shape(4, 32, 16) };
        let p = &mut s.create.project;
        p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(0)), audio, Clip::new(2, 0, 32, line)];
        (p.tempo, p.looped) = (vec![(16, 140.0)], Some((0, 32)));
        [0, 32].into_iter().for_each(|at| p.toggle_marker(at));
        s.create.history = crate::create::History::default();
        // What is launched is no part of the song, and undo leaves it.
        let plain = |s: &State| {
            let p = s.create.project.clone();
            let clips = p.clips.into_iter().map(|c| Clip { launched: false, ..c }).collect();
            crate::create::Project { clips, stage: Vec::new(), ..p }
        };
        let began = plain(&s);
        let (mut changed, mut lists) = (0, 0);
        for round in 0..250 {
            let before = plain(&s);
            // What a touch leads to elsewhere is not this page's.
            if s.view != View::Create || s.create.section != SONG {
                (s.view, s.create.section) = (View::Create, SONG);
            }
            (s.create.files, s.create.bars.more) = (false, false);
            if roll(12) == 0 {
                s.create.launch_mode();
            }
            s.create.list.tool = [Tool::Draw, Tool::Draw, Tool::Select, Tool::Paint, Tool::Slip][roll(5) as usize];
            paint_at(&mut s, w, h);
            let top = s.create.ruler.y - 60.0;
            let mut spot = || (roll(w as u32) as f32, top + roll((h - top) as u32) as f32);
            let (mut a, mut b) = (spot(), spot());
            let mut held = String::new();
            s.pointer_down(1, a.0, a.1);
            for _ in 0..roll(3) {
                a = (a.0 + roll(160) as f32 - 80.0, a.1 + roll(120) as f32 - 60.0);
                s.pointer_move(1, a.0, a.1);
            }
            if roll(3) == 0 {
                crate::clock::pass(long * 2);
                s.tick();
                held += "held ";
                paint_at(&mut s, w, h);
            }
            if roll(3) == 0 {
                held += "with a second finger ";
                s.pointer_down(2, b.0, b.1);
                for _ in 0..1 + roll(3) {
                    b = (b.0 + roll(160) as f32 - 80.0, b.1 + roll(120) as f32 - 60.0);
                    s.pointer_move(2, b.0, b.1);
                    a.0 += 9.0;
                    s.pointer_move(1, a.0, a.1);
                }
                if roll(2) == 0 {
                    s.pointer_up(2, b.1);
                    s.pointer_move(1, a.0 + 30.0, a.1);
                    s.pointer_up(1, a.1);
                } else {
                    s.pointer_up(1, a.1);
                    s.pointer_move(2, b.0 + 30.0, b.1);
                    s.pointer_up(2, b.1);
                }
            } else {
                s.pointer_up(1, a.1);
            }
            crate::clock::pass(long * 2);
            paint_at(&mut s, w, h);
            let (c, what) = (&s.create, format!("{w} wide, round {round}: {held}from {a:?}"));
            assert!(c.list.hold.is_none() && c.touch.pinch.is_none(), "{what} left {:?} held", c.list.hold);
            assert!(c.chosen_clips().iter().all(|&i| i < c.project.clips.len()), "{what} chose what is not there");
            assert!(c.song_px >= 0.25 && c.song_px <= 96.0 && c.song_x >= 0.0, "{what}: {} {}", c.song_px, c.song_x);
            changed += usize::from(plain(&s) != before);
            lists += usize::from(s.create.list.menu.is_some());
            if s.create.naming.is_some() {
                *s.create.typed_mut() = "12".into();
                s.create.typed_end(roll(2) == 0);
            }
        }
        assert!(changed > 25 && lists > 3, "{w} wide: {changed} touches changed the song, {lists} opened a list");
        for _ in 0..s.create.history_len() {
            s.create_key(Key::Char('z'), CTRL);
        }
        assert!(plain(&s) == began, "{w} wide: undone to the song it was");
    }
}

/// The SONG view as pictures on a landscape phone and a desktop, written where CREATE_SHOTS names.
#[test]
#[ignore = "writes pictures"]
fn song_shots() {
    let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let vox = std::path::Path::new(&dir).join("Vox.wav");
    let sing = |i: u32| {
        let t = i as f32 / 44_100.0;
        let loud = (t * 2.1).sin().abs() * (0.4 + 0.6 * (t * 0.7).cos().abs());
        (t * 1400.0).sin() * loud
    };
    let flat: Vec<f32> = (0..44_100 * 14).flat_map(|i| [sing(i); 2]).collect();
    std::fs::write(&vox, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    for (name, w, h, scale) in [
        ("song_phone", 2316u32, 1080u32, 2.6f32),
        ("song_phone_menu", 2316, 1080, 2.6),
        ("song_phone_shapes", 2316, 1080, 2.6),
        ("song_phone_drag", 2316, 1080, 2.6),
        ("song_desktop", 1920, 1080, 1.0),
        ("song_desktop_menu", 1920, 1080, 1.0),
        ("song_desktop_line", 1920, 1080, 1.0),
        ("song_desktop_live", 1920, 1080, 1.0),
        ("song_desktop_groups", 1920, 1080, 1.0),
        ("song_desktop_drop", 1920, 1080, 1.0),
        ("song_upright", 1080, 2316, 2.6),
        ("song_upright_point", 1080, 2316, 2.6),
    ] {
        let size = (w as f32 / scale, h as f32 / scale);
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        s.create.project = crate::create::template(2);
        let p = &mut s.create.project;
        let bar = p.bar_steps();
        let len = p.patterns[0].len;
        p.clips.clear();
        // One pattern per channel, so each track reads as its own part.
        let whole = p.patterns[0].clone();
        p.patterns = (0..5)
            .map(|k| {
                let mut one = whole.clone();
                one.name = p.channels[k].name.clone();
                (0..one.steps.len()).filter(|&j| j != k).for_each(|j| {
                    one.steps[j].fill(0);
                    one.notes[j].clear();
                });
                one
            })
            .collect();
        // The fourth plays chords, so a tune is seen to rise and fall in its clips.
        p.patterns[3].notes[3] = [[60, 63, 67], [58, 62, 65], [56, 60, 63], [58, 62, 70]]
            .iter()
            .zip(0..)
            .flat_map(|(keys, i)| keys.map(|key| crate::create::Note::new(i * 4 * STEP, 4 * STEP, key, 100)))
            .collect();
        for (track, from, to) in [(0, 0, 16), (1, 4, 16), (2, 8, 16), (3, 4, 12), (4, 8, 16)] {
            for b in (from..to).step_by((len / bar).max(1) as usize) {
                let mut c = Clip::new(track, b * bar, len, Kind::Pattern(track));
                c.colour = [0, 1, 4, 6, 7][track];
                p.clips.push(c);
            }
        }
        let param = ParamId::new(1, Slot::Strip, STRIP_GAIN);
        let points = playlist_auto::shape(4, 8 * bar, 2 * bar);
        p.clips.push(Clip::new(6, 4 * bar, 8 * bar, Kind::Automation { param, points }));
        let line = p.clips.len() - 1;
        p.markers = ["Intro", "Build", "Drop"]
            .iter()
            .zip([0, 4, 8])
            .map(|(n, b)| crate::create::Marker { at: b * bar, name: (*n).into() })
            .collect();
        p.looped = Some((8 * bar, 12 * bar));
        p.tempo = vec![(4 * bar, 140.0), (8 * bar, 150.0), (12 * bar, 128.0)];
        p.metre = vec![(12 * bar, (3, 4))];
        let mut take = Clip::new(5, 2 * bar, 8 * bar, Kind::Audio(vox.clone()));
        (take.fades, take.curve) = ((bar, bar / 2), 3);
        p.clips.push(take);
        p.track_mut(1).mute = true;
        p.track_mut(5).name = "Lead vocal".into();
        p.track_mut(5).strip = 3;
        let audio = p.clips.len() - 1;
        s.create.cursor = 6 * bar;
        s.create.clip = Some(if name == "song_desktop_line" { line } else { audio });
        if name == "song_desktop_line" {
            s.create.list.row = 72.0;
        }
        if name == "song_desktop_groups" {
            // One group open and one folded, a tall track and a locked one.
            let p = &mut s.create.project;
            for t in [1, 2, 4, 5] {
                p.track_mut(t).under = true;
            }
            (p.track_mut(0).name, p.track_mut(3).name) = ("Drums".into(), "Tops".into());
            (p.track_mut(3).folded, p.track_mut(2).fixed, p.track_mut(6).size) = (true, true, 200);
        }
        if name == "song_desktop_live" {
            s.create.launch = true;
            for i in [0, 20, audio] {
                s.create.list.perf.launch(&mut s.create.project, i, None);
            }
        }
        paint_at(&mut s, size.0, size.1);
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.create.list.waves.collect();
        }
        if name == "song_phone_shapes" {
            s.create.clip = Some(line);
            s.create.open_menu(Menu::Shape, (300.0, 100.0));
            s.create.list.menu_since = None;
        }
        if name == "song_upright_point" {
            s.create.open_menu(Menu::Tempo(0), (120.0, 300.0));
            s.create.list.menu_since = None;
            s.create.rename(&mut State::new(None, |_| None, None, 48_000), Named::Song(Typed::Tempo(0)));
        }
        if name == "song_desktop_drop" {
            // A row of the browser under the finger, carried over the song.
            let r = s.rect_of(Target::Create(Cr::Item(4))).expect("the browser is beside the song");
            s.pointer_down(1, r.x + 20.0, r.y + 20.0);
            let at = on(&s, 36.0, 8.0, 0.5);
            let (name, what) = ("Vox".into(), rack_drop::Browsed::File(vox.clone()));
            s.create.carry = Some(Box::new(rack_drop::Carry { name, what, at, steps: 100 }));
        }
        if name == "song_phone_drag" {
            let (a, b) = (on(&s, 20.0, 0.0, 0.6), on(&s, 60.0, 2.0, 0.6));
            s.create_press(Cr::Lane, a);
            s.create_drag(Cr::Lane, b.0, b.1);
        }
        if name.ends_with("_menu") {
            s.create.open_menu(Menu::Clip, (400.0, 150.0));
            s.create.list.menu_since = None;
        }
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        p.begin(scale);
        crate::sugar::paint(&mut p, &mut s, size.0, size.1);
        let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
        gpu.render(&mut p, 0);
        gpu.read(|px| {
            let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
            for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                for c in row[..px.width as usize * 4].chunks(4) {
                    out.extend_from_slice(&[c[2], c[1], c[0]]);
                }
            }
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        });
    }
}
