use super::*;
use crate::graph::Clock;
use crate::rt_guard::assert_no_alloc;
use crate::tempo::{TempoMap, swing};

fn note(start: Tick, len: Tick, key: u8) -> Slid {
    (Note::new(start, len, key, 0.8), false)
}

fn arp(order: Arp) -> Figure {
    Figure { arp: Arpeggio { order, step: 240, ..Arpeggio::default() }, ..Figure::default() }
}

/// Each note's start, length and key.
fn told(all: &[Slid]) -> Vec<(Tick, Tick, u8)> {
    all.iter().map(|(n, _)| (n.start, n.len, n.key)).collect()
}

fn keys(all: &[Slid]) -> Vec<u8> {
    all.iter().map(|n| n.0.key).collect()
}

#[test]
fn a_run_takes_its_keys_in_each_order() {
    let chord = [note(0, 2400, 60), note(0, 2400, 64), note(0, 2400, 67), note(0, 2400, 71)];
    let run = |order| keys(&arp(order).run(chord.to_vec()));
    assert_eq!(run(Arp::Up)[..5], [60, 64, 67, 71, 60]);
    assert_eq!(run(Arp::Down)[..5], [71, 67, 64, 60, 71]);
    assert_eq!(run(Arp::UpDown)[..8], [60, 64, 67, 71, 67, 64, 60, 64]);
    assert_eq!(run(Arp::DownUp)[..8], [71, 67, 64, 60, 64, 67, 71, 67]);
    assert_eq!(run(Arp::Sticky)[..9], [60, 64, 67, 71, 71, 67, 64, 60, 60]);
    assert_eq!(run(Arp::Inward)[..5], [60, 71, 64, 67, 60]);
    assert_eq!(run(Arp::Outward)[..5], [67, 64, 71, 60, 67]);
    assert_eq!(run(Arp::Thumb)[..7], [60, 64, 60, 67, 60, 71, 60]);
    assert_eq!(run(Arp::Pinky)[..7], [60, 71, 64, 71, 67, 71, 60]);
    assert_eq!(run(Arp::Chord).len(), 40, "all four at each of ten steps");
    assert_eq!(run(Arp::Random), run(Arp::Random), "the same each time");
    for four in run(Arp::Shuffle)[..8].chunks(4) {
        let mut four = four.to_vec();
        four.sort_unstable();
        assert_eq!(four, [60, 64, 67, 71], "each once a round");
    }
    // One key alone is that key in every order.
    for order in Arp::ALL {
        assert!(keys(&arp(order).run(vec![note(0, 960, 50)])).iter().all(|k| *k == 50), "{order:?}");
    }
}

#[test]
fn octaves_repeats_and_the_gate_shape_a_run() {
    let mut f = arp(Arp::Up);
    (f.arp.octaves, f.arp.repeats, f.arp.gate) = (2, 2, 0.5);
    let got = f.run(vec![note(0, 1920, 60), note(0, 1920, 64)]);
    assert_eq!(keys(&got), [60, 60, 64, 64, 72, 72, 76, 76]);
    assert_eq!(told(&got)[1], (240, 120, 60));
    f.arp.gate = 1.5;
    let got = f.run(vec![note(0, 480, 60)]);
    assert_eq!(told(&got), [(0, 360, 60), (240, 240, 60)], "held into the next, and no longer than its keys");
    // What would be over the top of the keyboard comes back an octave at a time.
    assert_eq!(keys(&arp(Arp::Up).run(vec![note(0, 240, 120)])), [120]);
    (f.arp.octaves, f.arp.repeats) = (3, 1);
    assert_eq!(keys(&f.run(vec![note(0, 720, 110)])), [110, 122, 122]);
}

#[test]
fn a_pattern_rests_ties_shifts_slides_strikes_again_and_plays_the_chord() {
    let mut f = arp(Arp::Up);
    f.arp.gate = 0.5;
    f.arp.count = 6;
    f.arp.steps[1] = Step { does: Does::Rest, ..Step::PLAIN };
    f.arp.steps[2] = Step { shift: 12, level: 50, ..Step::PLAIN };
    f.arp.steps[3] = Step { does: Does::Tie, ..Step::PLAIN };
    f.arp.steps[4] = Step { does: Does::Chord, ..Step::PLAIN };
    f.arp.steps[5] = Step { hits: 2, glide: true, ..Step::PLAIN };
    let got = f.run(vec![note(0, 1680, 60), note(0, 1680, 64), note(0, 1680, 67)]);
    assert_eq!(
        told(&got),
        [
            (0, 120, 60),
            // The rest takes no key; the tie holds the next for two steps, half of which it sounds.
            (480, 240, 76),
            (960, 240 + OVER, 60),
            (960, 240 + OVER, 64),
            (960, 240 + OVER, 67),
            (1200, 60, 67),
            (1320, 60, 67),
            (1440, 120, 60),
        ]
    );
    assert_eq!(got.iter().map(|n| n.1).collect::<Vec<_>>(), [false, false, false, false, false, true, false, false]);
    assert!((got[1].0.velocity - 0.4).abs() < 1e-6, "half as loud");
}

#[test]
fn keys_that_overlap_are_one_run_and_the_next_chord_starts_over_unless_it_keeps_time() {
    // A bass held under a melody, which comes in off the steps.
    let mut f = arp(Arp::Up);
    let got = f.run(vec![note(0, 960, 40), note(500, 460, 60)]);
    assert_eq!(told(&got), [(0, 240, 40), (240, 240, 40), (480, 240, 40), (720, 240, 60)]);
    // Chords played a little over one another are still two.
    let two = [note(0, 1000, 60), note(0, 1000, 64), note(960, 960, 62), note(960, 960, 65)];
    assert_eq!(keys(&f.run(two.to_vec())), [60, 64, 60, 64, 62, 65, 62, 65]);
    assert_eq!(f.run(two.to_vec()).iter().map(|n| n.0.start).max(), Some(1680));
    // In step with the song: a chord a little late plays at once, one very late on the next step, both from where
    // the run is by then.
    f.arp.restart = false;
    let late = [note(30, 690, 60), note(30, 690, 64), note(1140, 540, 62), note(1140, 540, 65)];
    assert_eq!(
        told(&f.run(late.to_vec())),
        [(30, 210, 60), (240, 240, 64), (480, 240, 60), (1200, 240, 65), (1440, 240, 62)]
    );
    // The step heard is told by where the run is.
    f.arp.count = 3;
    let at = |f: &Figure, t| f.step_at(two.to_vec(), t);
    assert_eq!([at(&f, 0), at(&f, 700), at(&f, 960), at(&f, 1950)], [Some(0), Some(2), Some(1), None]);
    f.arp.restart = true;
    assert_eq!([at(&f, 959), at(&f, 960)], [Some(0), Some(0)]);
    f.arp.count = 0;
    assert_eq!(at(&f, 0), None);
    f.arp.restart = false;
    // A note too short to reach a step is heard all the same.
    assert_eq!(told(&f.run(vec![note(140, 60, 60)])), [(140, 60, 60)]);
}

#[test]
fn a_chord_is_turned_spread_strummed_and_weighed() {
    let over = |v: Voicing, key| v.lay(&[0, 4, 7], key).iter().collect::<Vec<_>>();
    let v = Voicing::default();
    assert_eq!(over(v, 60), [0, 4, 7]);
    assert_eq!(over(Voicing { turn: 1, ..v }, 60), [4, 7, 12]);
    assert_eq!(over(Voicing { turn: -1, ..v }, 60), [-5, 0, 4]);
    assert_eq!(over(Voicing { spread: Spread::Open, ..v }, 60), [-8, 0, 7]);
    assert_eq!(over(Voicing { spread: Spread::Wide, ..v }, 60), [0, 7, 16]);
    assert_eq!(over(Voicing { bass: true, turn: 1, ..v }, 60), [-12, 4, 7, 12]);
    // All twelve lie about where the one on C does.
    let level = Voicing { level: true, ..v };
    assert_eq!(over(level, 60), [0, 4, 7]);
    for key in 60..72u8 {
        let middle = over(level, key).iter().map(|t| t + i32::from(key)).sum::<i32>() as f32 / 3.0;
        assert!((middle - 63.67).abs() <= 2.5, "{key}: {middle}");
    }

    let on = [v.lay(&[0, 4, 7], 0); 12];
    let mut f = Figure { chord: Chord { on, strum: 20, way: Strum::Both, tilt: 1.0 }, ..Figure::default() };
    let two = || vec![note(0, 480, 60), note(480, 480, 62)];
    let got = f.chords(two());
    assert_eq!(told(&got)[..3], [(0, 480, 60), (20, 460, 64), (40, 440, 67)]);
    assert_eq!(told(&got)[3..], [(480, 480, 69), (500, 460, 66), (520, 440, 62)], "and back down");
    assert!(got[0].0.velocity < got[1].0.velocity && got[2].0.velocity == 0.8, "the top the loudest");
    // Taken apart by an arpeggio it is not strummed, and shared tones are one.
    f.arp.order = Arp::Up;
    assert!(f.chords(two()).iter().all(|n| n.0.start % 480 == 0));
    assert_eq!(keys(&f.chords(vec![note(0, 480, 60), note(0, 480, 64)])), [60, 64, 67, 68, 71]);
    f.drums = true;
    assert_eq!(f.chords(two()).len(), 2, "a drum is no chord");
}

/// Plays `f` on keys pressed and let go at frames, a buffer at a time, and gives what sounded: start, end, key.
fn live(f: Figure, clock: Clock, hands: &[(usize, u8, bool)], frames: usize) -> Vec<(usize, usize, u8)> {
    let mut tempo = TempoMap::new(120.0);
    // Two frames to a tick.
    tempo.prepare(3840.0);
    let mut k = Keys::new(f, 3840.0);
    let (mut open, mut out) = (Vec::<(usize, u8)>::new(), Vec::new());
    for at in (0..frames).step_by(64) {
        for &(_, key, down) in hands.iter().filter(|h| (at..at + 64).contains(&h.0)) {
            assert_no_alloc(|| if down { k.press(key, 0.8) } else { k.release(key, true) });
        }
        let clock = Clock { pos: if clock.playing { clock.pos + at as u64 } else { clock.pos }, ..clock };
        let now = Now { tempo: &tempo, clock, from: 0, frames: 64 };
        let mut due = [None; 128];
        assert_no_alloc(|| due.iter_mut().zip(k.play(&now)).for_each(|(to, d)| *to = Some(d)));
        for d in due.into_iter().flatten() {
            let was = open.iter().position(|o| o.1 == d.key).map(|o| open.remove(o));
            assert!(d.velocity > 0.0 || was.is_some(), "only what sounds is let go");
            out.extend(was.map(|(on, key)| (on, at + d.at, key)));
            if d.velocity > 0.0 {
                open.push((at + d.at, d.key));
            }
        }
    }
    assert!(open.is_empty(), "{open:?} still sound");
    out.sort_unstable();
    out
}

const STILL: Clock = Clock { pos: 0, playing: false, wrapped: None };
const SONG: Clock = Clock { pos: 0, playing: true, wrapped: None };

#[test]
fn keys_played_live_run_as_written_ones_do() {
    let mut f = arp(Arp::UpDown);
    f.arp.octaves = 2;
    f.arp.count = 5;
    f.arp.steps[1].hits = 3;
    f.arp.steps[2].does = Does::Tie;
    f.arp.steps[3] = Step { shift: 7, glide: true, ..Step::PLAIN };
    f.arp.steps[4].does = Does::Chord;
    f.arp.gate = 0.75;
    f.chord.on = [Voicing::default().lay(&[0, 3, 7], 0); 12];
    let written = f.run(f.chords(vec![note(0, 3200, 48)]));
    let written: Vec<_> = written.iter().map(|(n, _)| (n.start as usize * 2, n.key)).collect();
    for clock in [STILL, SONG] {
        let played = live(f, clock, &[(0, 48, true), (6400, 48, false)], 8000);
        let played: Vec<_> = played.iter().map(|n| (n.0, n.2)).collect();
        assert_eq!(played, written, "playing: {}", clock.playing);
    }
}

#[test]
fn a_live_run_keeps_the_songs_time_and_swing() {
    let mut f = arp(Arp::Up);
    f.arp.gate = 0.5;
    // Pressed a little after a step it plays at once, and then on the steps; well after one it waits.
    let early = live(f, Clock { pos: 100, ..SONG }, &[(0, 60, true), (900, 60, false)], 1600);
    assert_eq!(early, [(0, 140, 60), (380, 620, 60), (860, 1100, 60)]);
    let late = live(f, Clock { pos: 400, ..SONG }, &[(0, 60, true), (900, 60, false)], 1600);
    assert_eq!(late, [(80, 320, 60), (560, 800, 60)]);
    f.arp.swing = 1.0;
    let swung = live(f, SONG, &[(0, 60, true), (1600, 60, false)], 2400);
    assert_eq!(swung.iter().map(|n| n.0).collect::<Vec<_>>(), [0, 720, 960], "every other step half as late again");
    let alone = live(f, STILL, &[(0, 60, true), (1600, 60, false)], 2400);
    assert_eq!(alone.iter().map(|n| n.0).collect::<Vec<_>>(), [0, 720, 960]);
}

#[test]
fn hold_keeps_the_last_keys_until_the_next() {
    let mut f = arp(Arp::Up);
    (f.arp.gate, f.arp.hold) = (0.5, true);
    let mut k = Keys::new(f, 3840.0);
    let mut tempo = TempoMap::new(120.0);
    tempo.prepare(3840.0);
    let now = Now { tempo: &tempo, clock: STILL, from: 0, frames: 480 };
    let on = |k: &mut Keys| k.play(&now).filter(|d| d.velocity > 0.0).map(|d| d.key).collect::<Vec<_>>();
    k.press(60, 0.8);
    k.press(64, 0.8);
    k.release(60, true);
    k.release(64, true);
    assert_eq!([on(&mut k), on(&mut k), on(&mut k)], [[60], [64], [60]]);
    k.press(50, 0.8);
    assert_eq!([on(&mut k), on(&mut k)], [[50], [50]], "the next keys take their place");
    k.release(50, true);
    // Turned off, what nobody holds stops.
    f.arp.hold = false;
    k.take_up(f, true);
    assert!(on(&mut k).is_empty());
    k.play(&now).for_each(drop);
    assert!(!k.busy());
    // One only heard, as a sound is picked, is not held on.
    f.arp.hold = true;
    k.take_up(f, true);
    k.press(50, 0.8);
    k.release(50, false);
    assert_eq!([on(&mut k), on(&mut k)], [vec![50], vec![]]);
    k.press(50, 0.8);
    k.clear();
    assert!(!k.busy() && on(&mut k).is_empty(), "a stop lets go of all");
}

#[test]
fn a_live_chord_sounds_while_its_key_is_down_and_moves_with_it() {
    let mut f = Figure::default();
    f.chord.on = [Voicing::default().lay(&[0, 4, 7], 0); 12];
    f.chord.strum = 50;
    let got = live(f, STILL, &[(0, 60, true), (640, 60, false)], 1000);
    assert_eq!(got, [(0, 640, 60), (100, 640, 64), (200, 640, 67)]);
    // Let go in the middle of the strum, the rest of it is not struck.
    assert_eq!(live(f, STILL, &[(0, 60, true), (128, 60, false)], 1000), [(0, 128, 60), (100, 128, 64)]);
    // Two keys with a tone in common: the later sounds it, and letting the first go leaves it.
    f.chord.strum = 0;
    let got = live(f, STILL, &[(0, 60, true), (64, 64, true), (128, 60, false), (256, 64, false)], 640);
    assert_eq!(got.iter().filter(|n| n.2 == 64).collect::<Vec<_>>(), [&(0, 64, 64), &(64, 256, 64)]);
    let mut k = Keys::new(f, 3840.0);
    let mut tempo = TempoMap::new(120.0);
    tempo.prepare(3840.0);
    k.press(60, 0.8);
    k.play(&Now { tempo: &tempo, clock: STILL, from: 0, frames: 64 }).for_each(drop);
    let mut bent = Vec::new();
    k.moved(60, [1.0, 0.0, 0.0], |key, m| bent.push((key, m[0])));
    assert_eq!(bent, [(60, 1.0), (64, 1.0), (67, 1.0)]);
}

#[test]
fn more_keys_than_there_is_room_for_end_all_the_same() {
    let mut f = arp(Arp::Chord);
    f.chord.on = [Voicing { bass: true, ..Voicing::default() }.lay(&[0, 3, 7, 10, 14, 17, 21], 0); 12];
    f.arp.steps[0].hits = 4;
    f.arp.count = 1;
    let hands: Vec<_> = (0..60).map(|k| (0, 30 + k, true)).chain((0..60).map(|k| (3000, 30 + k, false))).collect();
    let got = live(f, SONG, &hands, 6400);
    assert!(got.len() > 300 && got.iter().all(|n| n.1 <= 3000 + 480));
}

#[test]
fn a_player_out_of_the_engine_runs_in_the_songs_time_and_lets_all_go() {
    let mut tempo = TempoMap::new(120.0);
    tempo.prepare(3840.0);
    let mut f = arp(Arp::Up);
    f.arp.gate = 0.5;
    let mut player = Player::new(f, tempo.clone());
    player.key(60, 0.8, true);
    let mut got = Vec::new();
    // A few frames at a time, as a thread's clock hands them out, from a little before the song's second step.
    for at in (470..1200).step_by(7) {
        player.run(Some(at), 7, |key, v| got.push((at, key, v > 0.0)));
    }
    let on: Vec<u64> = got.iter().filter(|g| g.2).map(|g| g.0).collect();
    assert_eq!(on, [477, 960 - 960 % 7 + 1], "within a look of each step");
    f.arp.order = Arp::Off;
    player.take_up(f, tempo);
    player.run(Some(1200), 7, |_, _| {});
    player.key(64, 0.8, true);
    player.run(None, 7, |_, _| {});
    let mut left = Vec::new();
    player.stop(|key, v| left.push((key, v)));
    assert_eq!(left, [(64, 0.0)]);
    assert!(!player.busy());
}

#[test]
fn a_key_tapped_faster_than_a_block_is_heard() {
    let plain = live(Figure::default(), STILL, &[(0, 36, true), (1, 36, false)], 640);
    assert_eq!(plain, [(0, 1, 36)]);
    let mut f = arp(Arp::Up);
    f.arp.gate = 0.5;
    assert_eq!(live(f, STILL, &[(0, 60, true), (1, 60, false)], 1600), [(0, 240, 60)]);
    // Too late for the step it fell in and let go before the next, it plays on that one.
    let late =
        live(f, Clock { pos: 400, ..SONG }, &[(0, 60, true), (3, 64, true), (5, 60, false), (9, 64, false)], 1600);
    assert_eq!(late, [(80, 320, 60)], "one note, as there was one step");
}

#[test]
fn a_tap_waiting_for_its_step_outlives_an_edit_of_the_song() {
    let f = arp(Arp::Up);
    let mut k = Keys::new(f, 3840.0);
    let mut tempo = TempoMap::new(120.0);
    tempo.prepare(3840.0);
    k.press(60, 0.8);
    let mut on = Vec::new();
    for at in (400..1000u64).step_by(64) {
        k.play(&Now { tempo: &tempo, clock: Clock { pos: at, ..SONG }, from: 0, frames: 64 })
            .for_each(|d| on.extend((d.velocity > 0.0).then_some(at + d.at as u64)));
        if at == 400 {
            k.release(60, true);
            k.take_up(f, true);
        }
    }
    assert_eq!(on, [480]);
}

#[test]
fn heavy_swing_loses_no_short_step() {
    let mut f = arp(Arp::Up);
    (f.arp.step, f.arp.swing, f.arp.gate) = (60, 0.6, 0.1);
    let mut want: Vec<usize> = (0..32).map(|k| 2 * swing(k * 60, 240, 0.6) as usize).collect();
    want.sort_unstable();
    want.dedup();
    for clock in [STILL, SONG] {
        let mut got: Vec<usize> =
            live(f, clock, &[(0, 60, true), (4600, 60, false)], 5200).iter().map(|n| n.0).collect();
        got.dedup();
        assert!(want.iter().filter(|w| **w < 3800).all(|w| got.contains(w)), "playing {}: {got:?}", clock.playing);
        assert!(got.iter().filter(|g| **g < 3800).all(|g| want.contains(g)), "and adds none: {got:?}");
    }
}

#[test]
fn what_ties_hold_ends_soon_after_the_key_is_let_go() {
    let mut f = arp(Arp::Up);
    f.arp.count = 16;
    f.arp.steps[1..16].fill(Step { does: Does::Tie, ..Step::PLAIN });
    let got = live(f, STILL, &[(0, 60, true), (192, 60, false)], 8000);
    assert_eq!(got, [(0, 192 + 480, 60)], "a step at the most");
}

#[test]
fn fingers_a_little_apart_strike_one_chord() {
    let mut f = arp(Arp::Chord);
    f.arp.gate = 0.5;
    let hands = [(0, 60, true), (64, 64, true), (128, 67, true), (640, 60, false), (640, 64, false), (640, 67, false)];
    let got = live(f, STILL, &hands, 1600);
    assert_eq!(got[..3], [(0, 240, 60), (64, 240, 64), (128, 240, 67)], "joined, and ended together");
    assert_eq!(got.len(), 6);
}

#[test]
fn a_key_struck_again_takes_over_and_dice_fall_by_where_the_chord_starts() {
    // A sample's steps ring on: the second, louder, takes over where it starts.
    let mut two = vec![note(0, 4000, 60), note(960, 4000, 60)];
    two[1].0.velocity = 0.3;
    let got = arp(Arp::Up).play(two);
    assert!(got.iter().all(|(n, _)| (n.velocity == 0.3) == (n.start >= 960)));
    let at = |start: Tick| {
        let all = [60, 62, 64, 65, 67].map(|k| note(start, 3840, k)).to_vec();
        keys(&arp(Arp::Random).run(all))
    };
    assert_eq!(at(960), at(960));
    assert_ne!(at(0), at(960));
}

#[test]
fn a_chord_keeps_the_tone_a_short_note_strikes_again() {
    let mut f = arp(Arp::Up);
    f.chord.on = [Voicing::default().lay(&[0, 4, 7], 0); 12];
    let got = f.play(vec![note(0, 3840, 60), note(960, 240, 64)]);
    let after: Vec<u8> = got.iter().filter(|n| n.0.start >= 1920).map(|n| n.0.key).collect();
    assert!([60, 64, 67].iter().all(|k| after.contains(k)), "{after:?}");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn a_run_on_its_own_strikes_each_step_once_whatever_the_blocks() {
    let mut tempo = TempoMap::new(120.0);
    for (rate, frames, bpm) in
        [(48_000.0, 480, 120.0), (44_100.0, 441, 133.0), (48_000.0, 64, 97.3), (44_100.0, 511, 120.0)]
    {
        tempo.set(0, bpm);
        tempo.prepare(rate);
        let mut k = Keys::new(arp(Arp::Up), rate as f32);
        k.press(60, 0.8);
        let (mut at, mut on) = (0usize, Vec::new());
        while at < rate as usize * 60 {
            for from in (0..frames).step_by(64) {
                let now = Now { tempo: &tempo, clock: STILL, from, frames: 64.min(frames - from) };
                on.extend(k.play(&now).filter(|d| d.velocity > 0.0).map(|d| at + from + d.at));
            }
            at += frames;
        }
        let step = rate * 15.0 / bpm;
        for (n, on) in on.iter().enumerate() {
            assert!((*on as f64 - n as f64 * step).abs() <= 1.0, "step {n} at {on}, {rate} {frames} {bpm}");
        }
        assert_eq!(on.len(), (at as f64 / step).ceil() as usize);
    }
}

#[test]
fn ties_are_short_for_a_tap_too() {
    let mut f = arp(Arp::Up);
    f.arp.count = 16;
    f.arp.steps[1..16].fill(Step { does: Does::Tie, ..Step::PLAIN });
    assert_eq!(live(f, STILL, &[(0, 60, true), (1, 60, false)], 9000), [(0, 480, 60)]);
    let late = live(f, Clock { pos: 400, ..SONG }, &[(0, 60, true), (3, 60, false)], 9000);
    assert_eq!(late, [(80, 560, 60)]);
}

#[test]
fn keys_echo_as_long_as_they_were_held_and_an_arpeggio_note_by_note() {
    let echoes = Echoes { count: 2, step: 240, fall: 0.5, pitch: 12 };
    let mut f = Figure { echoes, ..Figure::default() };
    let hands = [(0, 60, true), (192, 60, false)];
    assert_eq!(live(f, STILL, &hands, 2000), [(0, 192, 60), (480, 672, 72), (960, 1152, 84)]);
    // Let go only after its echoes began, they still last as long.
    let long = [(0, 60, true), (640, 60, false)];
    assert_eq!(live(f, STILL, &long, 2000), [(0, 640, 60), (480, 1120, 72), (960, 1600, 84)]);
    f.echoes.fall = 0.01;
    assert_eq!(live(f, STILL, &hands, 2000).len(), 1, "too soft to hear, none comes");
    let mut f = arp(Arp::Up);
    (f.arp.gate, f.echoes) = (0.5, Echoes { count: 1, step: 120, ..echoes });
    assert_eq!(live(f, STILL, &[(0, 60, true), (64, 60, false)], 2000), [(0, 240, 60), (240, 480, 72)]);
}
