//! The studio's plugin slots with the real helper and a real CLAP plugin (the `djsugar-test-clap` gain).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use djsugar_studio::fx::{EffectKind, EffectSpec, PluginFormat, PluginRef};
use djsugar_studio::plugin::{Phase, Place};
use djsugar_studio::project::{Project, TrackSource};
use djsugar_studio::{
    Bank, Clip, Command, Engine, Note, PPQ, ParamId, Sample, Setup, Slot, Studio, Target, connect, render,
};

const RATE: f32 = 48_000.0;
/// The test plugin's gain (0 to 2) and the switch that writes tempo and key into the sound.
const GAIN: u32 = 1;
const TEMPO_OUT: u32 = 2;
const TONE: u32 = 3;
const AHEAD: u32 = 4;

fn helper() -> PathBuf {
    env!("CARGO_BIN_EXE_djsugar-plugin-host").into()
}

fn test_plugin() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let target = helper().parent().unwrap().parent().unwrap().to_path_buf();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let mut build = std::process::Command::new(cargo);
        build.args(["build", "-q", "-p", "djsugar-test-clap", "--target-dir"]).arg(&target);
        assert!(build.status().expect("cargo runs").success(), "the test plugin builds");
        let name = format!("{}djsugar_test_clap{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        target.join("debug").join(name)
    })
    .clone()
}

fn gain(knobs: &[u32]) -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        file: test_plugin(),
        id: "io.github.winnerspiros.djsugar.test-gain".into(),
        state: None,
        knobs: knobs.to_vec(),
    }
}

fn insert(p: PluginRef, params: &[f32]) -> EffectSpec {
    EffectSpec { params: params.to_vec(), ..EffectSpec::new(EffectKind::Plugin(p)) }
}

fn setup() -> Setup {
    Setup { plugin_helper: Some(helper()), ..Setup::new(RATE) }
}

/// A song of one steady level for a minute on one track, whose id comes with it.
fn song(level: f32) -> (Project, Bank, u16) {
    let mut bank = Bank::default();
    bank.insert(1, Sample::mono(RATE, vec![level; 60 * RATE as usize]));
    let mut p = Project::new("Plugins");
    let t = p.add_track("Level", TrackSource::Audio);
    p.track_mut(t).unwrap().clips.push(Clip::audio(0, 120 * PPQ, 1));
    (p, bank, t)
}

fn at(strip: u16, slot: u8) -> Place {
    Place { strip, slot: Slot::Insert(slot) }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn is_running(s: &Studio, place: Place) -> bool {
    s.plugins().phase(place) == Some(Phase::Running)
}

/// Plays a little at about the speed of real time and gives the last level heard.
fn play(e: &mut Engine) -> f32 {
    let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
    for _ in 0..12 {
        e.process_planar(&mut l, &mut r);
        std::thread::sleep(Duration::from_millis(5));
    }
    l[255]
}

/// Plays until the level heard is `want`: on a machine busy with other work a block may come back late, and is dry
/// then by design, so no single moment is judged.
fn comes_to(e: &mut Engine, want: f32, what: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let got = play(e);
        if close(got, want) {
            return;
        }
        assert!(Instant::now() < end, "{what}: {got} for {want}");
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn a_render_waits_for_every_block_of_the_plugin_and_its_sidechain() {
    let (mut p, bank, t) = song(0.4);
    p.track_mut(t).unwrap().strip.inserts.push(insert(gain(&[GAIN]), &[0.25]));
    let level = |p: &Project| {
        let out = render(p, &bank, &setup(), Target::Master, (0, 2 * PPQ), 0.0);
        assert!(out.left[2000..].iter().all(|v| close(*v, out.left[2000])), "a block was lost");
        out.left[2000]
    };
    assert!(close(level(&p), 0.2), "half the level: a quarter of the gain knob's 0 to 2");
    p.track_mut(t).unwrap().strip.inserts[0].sidechain = Some(t);
    assert!(close(level(&p), 0.6), "the track's own sound comes back through the sidechain");
}

#[test]
fn a_plugin_that_puts_out_no_numbers_plays_dry() {
    let (mut p, bank, t) = song(0.4);
    // Its state is its gain: here one that is not a number.
    let broken = PluginRef { state: Some(f64::NAN.to_bits().to_le_bytes().to_vec()), ..gain(&[]) };
    let inserts = &mut p.track_mut(t).unwrap().strip.inserts;
    inserts.extend([insert(broken, &[]), EffectSpec::new(EffectKind::Width)]);
    let out = render(&p, &bank, &setup(), Target::Master, (0, PPQ), 0.0);
    assert!(close(out.left[4000], 0.4), "{}", out.left[4000]);
}

#[test]
fn an_edit_keeps_the_plugin_running_wherever_it_moves() {
    let (mut p, bank, t) = song(0.4);
    p.track_mut(t).unwrap().strip.inserts.push(insert(gain(&[GAIN]), &[]));
    let (studio, mut engine) = connect(&p, &bank, setup());
    studio.play();
    until("the plugin loads", || is_running(&studio, at(t, 0)));
    assert!(studio.plugins().changed() && studio.load(&p, &bank), "its delay is known now");
    let id = studio.plugins().process(at(t, 0)).unwrap();
    comes_to(&mut engine, 0.4, "the level");

    studio.set_param(ParamId::new(t, Slot::Insert(0), 0), 0.75);
    comes_to(&mut engine, 0.6, "the knob turned");
    until("the knob reads back", || close(studio.plugins().knobs(at(t, 0))[0].value, 0.75));
    assert_eq!(studio.plugins().knobs(at(t, 0))[0].name, "Gain");
    until("in the plugin's words", || studio.plugins().knobs(at(t, 0))[0].text == "1.50");

    p.track_mut(t).unwrap().strip.inserts.insert(0, EffectSpec::new(EffectKind::Width));
    studio.load(&p, &bank);
    assert_eq!(studio.plugins().process(at(t, 1)), Some(id), "the same helper, a slot further");
    comes_to(&mut engine, 0.6, "with the sound it had");

    // A sound the project brings back (undo, a preset) reaches the running plugin.
    let state = studio.plugins().state(at(t, 1)).unwrap();
    studio.set_param(ParamId::new(t, Slot::Insert(1), 0), 0.0);
    comes_to(&mut engine, 0.0, "the level");
    studio.plugins().state(at(t, 1)).unwrap();
    studio.load(&p, &bank);
    comes_to(&mut engine, 0.0, "a project without the newest sound does not undo it");
    let EffectKind::Plugin(kept) = &mut p.track_mut(t).unwrap().strip.inserts[1].kind else { unreachable!() };
    kept.state = Some(state);
    studio.load(&p, &bank);
    comes_to(&mut engine, 0.6, "the level");
    assert_eq!(studio.plugins().process(at(t, 1)), Some(id));

    // A sound just asked for is not loaded over itself when the project brings it: a knob turned since stays.
    let state = studio.plugins().state(at(t, 1)).unwrap();
    let EffectKind::Plugin(kept) = &mut p.track_mut(t).unwrap().strip.inserts[1].kind else { unreachable!() };
    kept.state = Some(state);
    studio.load(&p, &bank);
    studio.set_param(ParamId::new(t, Slot::Insert(1), 0), 0.5);
    comes_to(&mut engine, 0.4, "the level");
    studio.set_param(ParamId::new(t, Slot::Insert(1), 0), 0.75);
    comes_to(&mut engine, 0.6, "the level");

    // Another parameter on the knob keeps its value until the knob is turned.
    let slot = &mut p.track_mut(t).unwrap().strip.inserts[1];
    let EffectKind::Plugin(kept) = &mut slot.kind else { unreachable!() };
    kept.knobs = studio.plugins().suggested(at(t, 1));
    assert_eq!(kept.knobs.len(), 4);
    slot.params = vec![0.0; 4];
    studio.load(&p, &bank);
    comes_to(&mut engine, 0.6, "the level");
    let gain = studio.plugins().knobs(at(t, 1)).iter().position(|k| k.name == "Gain").unwrap();
    p.track_mut(t).unwrap().strip.inserts[1].params[gain] = 0.25;
    studio.load(&p, &bank);
    comes_to(&mut engine, 0.2, "the level");
    assert_eq!(studio.plugins().process(at(t, 1)), Some(id));

    p.track_mut(t).unwrap().strip.inserts.clear();
    studio.load(&p, &bank);
    assert_eq!(studio.plugins().phase(at(t, 1)), None);
    comes_to(&mut engine, 0.4, "the level");
}

#[test]
fn a_plugin_that_does_not_load_or_dies_leaves_the_sound_dry() {
    let (mut p, bank, t) = song(0.4);
    let missing = PluginRef { file: "/nowhere/at-all.clap".into(), ..gain(&[]) };
    p.track_mut(t).unwrap().strip.inserts.extend([insert(missing, &[]), insert(gain(&[GAIN]), &[0.25])]);
    let (studio, mut engine) = connect(&p, &bank, setup());
    studio.play();
    until("the plugin loads", || is_running(&studio, at(t, 1)));
    until("the other fails", || matches!(studio.plugins().phase(at(t, 0)), Some(Phase::Stopped(_))));
    comes_to(&mut engine, 0.2, "the level");
    let kill = |id: u32| {
        let mut kill = std::process::Command::new(if cfg!(windows) { "taskkill" } else { "kill" });
        if cfg!(windows) {
            kill.args(["/F", "/PID"])
        } else {
            kill.arg("-9")
        };
        assert!(kill.arg(id.to_string()).status().unwrap().success());
    };
    // The first time it is started again, with the knob where it was.
    let id = studio.plugins().process(at(t, 1)).unwrap();
    kill(id);
    comes_to(&mut engine, 0.4, "dry, not silent");
    until("it starts again", || {
        studio.collect();
        is_running(&studio, at(t, 1)) && studio.plugins().process(at(t, 1)) != Some(id)
    });
    comes_to(&mut engine, 0.2, "the level");
    // The second time it stays off until asked for.
    kill(studio.plugins().process(at(t, 1)).unwrap());
    until("it is stopped", || {
        studio.collect();
        matches!(studio.plugins().phase(at(t, 1)), Some(Phase::Stopped(_)))
    });
    comes_to(&mut engine, 0.4, "the level");
    studio.plugins().restart(at(t, 1));
    until("it runs again", || is_running(&studio, at(t, 1)));
    comes_to(&mut engine, 0.2, "the level");
}

#[test]
fn an_instrument_plugin_gets_its_notes_and_the_tempo() {
    let mut p = Project::new("Synth");
    p.tempo.set(0, 128.0);
    let t = p.add_track("Plugin", TrackSource::Plugin(gain(&[TEMPO_OUT])));
    let pat = p.add_pattern("Notes", PPQ, vec![Note::new(0, PPQ / 2, 64, 1.0)]);
    p.track_mut(t).unwrap().clips.push(Clip::pattern(PPQ, 4 * PPQ, pat));
    let bank = Bank::default();
    let (studio, mut engine) = connect(&p, &bank, setup());
    let place = Place { strip: t, slot: Slot::Source };
    until("the plugin loads", || is_running(&studio, place));
    studio.set_param(ParamId::new(t, Slot::Source, 0), 1.0);
    studio.send(Command::Play);
    let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
    let mut heard = Vec::new();
    for _ in 0..200 {
        engine.process_planar(&mut l, &mut r);
        heard.extend(l);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(heard.contains(&128.0), "the tempo");
    assert!(heard.contains(&64.0), "the key");
}

#[test]
fn a_plugin_that_changes_its_delay_is_made_up_for_anew() {
    let (mut p, bank, t) = song(0.4);
    p.track_mut(t).unwrap().strip.inserts.push(insert(gain(&[AHEAD, TONE]), &[]));
    let (studio, mut engine) = connect(&p, &bank, setup());
    studio.play();
    until("the plugin loads", || is_running(&studio, at(t, 0)));
    assert!(studio.plugins().changed());
    assert_eq!(studio.plugins().touched(), None);
    studio.set_param(ParamId::new(t, Slot::Insert(0), 0), 1.0);
    until("the app hears of the new delay", || {
        play(&mut engine);
        studio.collect();
        studio.plugins().changed()
    });
    assert!(is_running(&studio, at(t, 0)));
    studio.set_param(ParamId::new(t, Slot::Insert(0), 1), 0.7);
    let mut touched = None;
    until("the knob touched in its window is told", || {
        play(&mut engine);
        touched = studio.plugins().touched();
        touched.is_some()
    });
    let touched = touched.unwrap();
    assert_eq!((touched.place, touched.id, touched.name.as_str()), (at(t, 0), TONE, "Tone"));
    assert_eq!(studio.plugins().touched(), None, "told once");
}

#[test]
fn a_plugins_second_output_goes_to_the_strip_it_is_given() {
    let mut p = Project::new("Split");
    let plugin = PluginRef { id: "io.github.winnerspiros.djsugar.test-split".into(), ..gain(&[]) };
    let t = p.add_track("Drums", TrackSource::Plugin(plugin));
    let snare = p.add_bus("Snare");
    let bank = Bank::default();
    let levels = |p: &Project| {
        let targets = [Target::Stem(t), Target::Stem(snare), Target::Master];
        let out = djsugar_studio::renders(p, &bank, &setup(), &targets, (0, PPQ), 0.0, &mut |_| true).unwrap();
        out.iter().map(|s| s.left[2000]).collect::<Vec<_>>()
    };
    // The plugin puts out 1 and 2: together on the track until the second is sent elsewhere.
    assert_eq!(levels(&p), [3.0, 0.0, 3.0]);
    p.track_mut(t).unwrap().outputs = vec![snare];
    assert_eq!(levels(&p), [1.0, 2.0, 3.0]);
    p.strip_mut(snare).unwrap().gain_db = -6.0206;
    let after = levels(&p);
    assert!(close(after[1], 1.0) && close(after[2], 2.0), "{after:?}");
    let (studio, _engine) = connect(&p, &bank, setup());
    let place = Place { strip: t, slot: Slot::Source };
    until("the plugin loads", || is_running(&studio, place));
    assert_eq!(studio.plugins().outputs(place), ["Snare"]);
}
