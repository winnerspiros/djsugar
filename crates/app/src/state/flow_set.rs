//! Flow's listening harness: a set of real songs queued in the player and mixed by Flow with the real planner and
//! engine on a clock it moves, faster than real time (`FLOW_SET=list FLOW_SET_OUT=dir cargo test --release -p
//! djsugar flow_set -- --ignored`, `FLOW_SET_MODE=pool` to let Flow order the songs); it writes what was heard and done for `scripts/flow-eval` (see its README).

use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Control, DECKS, Job, State, Target, View, library};

/// Frames the engine renders between two ticks: 21 ms at 48 kHz, a phone's frame or so.
const STEP: usize = 1024;

/// A WAV of 16-bit samples written as it goes; the sizes are put in at the end.
struct Wav {
    out: BufWriter<std::fs::File>,
    channels: u16,
    frames: u64,
}

impl Wav {
    fn create(path: &Path, channels: u16, rate: u32) -> std::io::Result<Self> {
        let mut out = BufWriter::new(std::fs::File::create(path)?);
        let block = channels * 2;
        out.write_all(b"RIFF\0\0\0\0WAVEfmt ")?;
        out.write_all(&16u32.to_le_bytes())?;
        out.write_all(&1u16.to_le_bytes())?;
        out.write_all(&channels.to_le_bytes())?;
        out.write_all(&rate.to_le_bytes())?;
        out.write_all(&(rate * u32::from(block)).to_le_bytes())?;
        out.write_all(&block.to_le_bytes())?;
        out.write_all(&16u16.to_le_bytes())?;
        out.write_all(b"data\0\0\0\0")?;
        Ok(Self { out, channels, frames: 0 })
    }

    fn frame(&mut self, samples: &[f32]) -> std::io::Result<()> {
        for &x in samples {
            let v = (x.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            self.out.write_all(&v.to_le_bytes())?;
        }
        self.frames += 1;
        Ok(())
    }

    fn finish(mut self) -> std::io::Result<()> {
        let data = self.frames * u64::from(self.channels) * 2;
        let data = u32::try_from(data).unwrap_or(u32::MAX);
        self.out.flush()?;
        let f = self.out.get_mut();
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&data.saturating_add(36).to_le_bytes())?;
        f.seek(SeekFrom::Start(40))?;
        f.write_all(&data.to_le_bytes())?;
        Ok(())
    }
}

fn line(out: &mut impl Write, v: &serde_json::Value) {
    let _ = writeln!(out, "{v}");
}

/// What a deck has loaded, as the harness reports it.
fn song(s: &State, d: usize) -> Option<serde_json::Value> {
    let l = s.decks[d].loaded.as_ref()?;
    let library::Source::File(path) = &l.entry.source else { return None };
    let st = l.structure.as_ref();
    Some(json!({
        "deck": d,
        "load": s.decks[d].load_number,
        "path": path.display().to_string(),
        "title": &*l.entry.title,
        "artist": &*l.entry.artist,
        "seconds": l.frames as f64 / f64::from(l.rate.max(1)),
        "rate": l.rate,
        "sounding": [l.sounding.0 as f64 / f64::from(l.rate.max(1)), l.sounding.1 as f64 / f64::from(l.rate.max(1))],
        "bpm": l.grid.map(|g| g.bpm),
        "first_beat": l.grid.map(|g| g.first_beat),
        "key": l.key.map(|k| json!({"tonic": k.tonic, "minor": k.minor})),
        "bar": st.map(|t| t.bar),
        "first": st.map(|t| t.first),
        "sung": st.map(|t| t.vocals.sung.clone()),
        "sections": st.map(|t| t.sections.iter().map(|x| json!([x.from, x.to, format!("{:?}", x.label), x.vocal])).collect::<Vec<_>>()),
        "skips": &l.skips,
        "lufs": l.level.map(|v| v.lufs),
        "peak": l.level.map(|v| v.peak),
        "auto_gain_db": (200.0 * s.decks[d].auto_gain.max(1e-6).log10()).round() / 10.0,
    }))
}

fn plan(p: &crate::flow::Plan) -> serde_json::Value {
    json!({
        "describe": crate::flow::compose::describe(p),
        "recipe": crate::flow::craft::Recipe::of(p).map(|r| r.name()),
        "busy": crate::flow::craft::busy(p),
        "marks": crate::flow::craft::marks(p),
        "kind": format!("{:?}", p.kind),
        "out_at": p.out_at,
        "in_at": p.in_at,
        "bars": p.bars,
        "swap": p.swap,
        "rate": p.rate,
        "shift": p.shift,
        "stems": p.stems,
        "double_vocal": p.double_vocal,
        "curve": format!("{:?}", p.curve),
        "looped": p.looped,
        "layers": p.layers.iter().flatten().count(),
        // Each layer as the move prior names it ("new" where it has no rate for it).
        "layer_types": p.layers.iter().flatten().map(|l| crate::flow::compose::move_type(l).unwrap_or("new")).collect::<Vec<_>>(),
        "shape": crate::flow::seamplan::Shape::of(p).name(),
        "sources": crate::flow::seamplan::sources(p),
        "novel": crate::flow::seamplan::novel(p),
        "line": crate::flow::journal::plan_line(p, "a", "b", 0, 0),
    })
}

/// Plays `files` as a queue in the player with Flow mixing, into `out`; with `pool`, the first plays and Flow's
/// station picks the rest from the others as it would from a library, so its ranker is heard too.
fn play_set(files: &[PathBuf], out: &Path, pool: bool) -> std::io::Result<()> {
    djsugar_engine::offline::enable();
    std::fs::create_dir_all(out)?;
    // The app's log, kept beside the set: why a plan was refused or dropped is told there.
    let log = out.join("djsugar.log");
    let _ = std::fs::remove_file(&log);
    crate::log::keep_at(log);
    crate::log::set(true);
    // The beats and stems models, as the phone has them.
    crate::models::install();
    #[cfg(any(windows, target_os = "linux"))]
    crate::models::desktop();
    let fetch = std::time::Instant::now();
    while crate::models::fetching() && fetch.elapsed() < std::time::Duration::from_secs(900) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let control = Control::start(|_| None);
    let rate = control.rate();
    let mut s = State::new(Some(control), |_| None, None, rate);
    s.view = View::Lib;
    s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
    let found: Vec<library::Entry> = files
        .iter()
        .map(|f| {
            let name = f.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            library::file(f.clone(), &name, "", "Music")
        })
        .collect();
    s.jobs.0.send((Job::Scan(Some(found), false, super::OnDisk::new()), None)).expect("scan");
    let index =
        |s: &State, f: &Path| s.entries.iter().position(|e| matches!(&e.source, library::Source::File(p) if &**p == f));
    // The library settles (scanned, sorted) before a song is picked from it, as a user's would.
    let mut line_up = Vec::new();
    for _ in 0..500 {
        s.tick();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let now: Vec<usize> = files.iter().filter_map(|f| index(&s, f)).collect();
        if now.len() == files.len() && now == line_up {
            break;
        }
        line_up = now;
    }
    assert_eq!(line_up.len(), files.len(), "every file is in the library");
    if let Some(c) = &s.control {
        // The decks' outputs carry each deck as the master hears it.
        c.put("[Master]", "deck_tap", 2.0);
    }
    s.listen_play(line_up[0]);
    s.listen.radio = false;
    let first =
        s.decks.iter().find_map(|d| d.asked.as_ref().or(d.loaded.as_ref().map(|l| &l.entry)).map(|e| e.title.clone()));
    eprintln!("flow_set: {} songs queued, the first asked for: {first:?}", line_up.len());

    let mut master = Wav::create(&out.join("master.wav"), 2, rate)?;
    let mut decks = Wav::create(&out.join("decks.wav"), DECKS as u16, rate)?;
    let mut timeline = BufWriter::new(std::fs::File::create(out.join("timeline.jsonl"))?);
    let mut songs = BufWriter::new(std::fs::File::create(out.join("songs.jsonl"))?);
    let mut plans = BufWriter::new(std::fs::File::create(out.join("plans.jsonl"))?);
    let total: f64 = files.len() as f64 * 420.0;
    let (mut t, mut frames) = (0.0f64, 0u64);
    let mut seen: [Option<serde_json::Value>; DECKS] = Default::default();
    let mut running: Option<u32> = None;
    // Each song heard, with the deck and load it was heard on.
    let mut keys_played: Vec<(String, usize, u64)> = Vec::new();
    let mut again = false;
    let mut replays: Vec<(usize, u64)> = Vec::new();
    // When a song was last heard for the first time: ten minutes on without one, the set is stuck.
    let mut news = 0.0f64;
    let mut planned: Option<(u64, u64, u64, u64)> = None;
    let mut rode: Option<u64> = None;
    let mut steps = 0u64;
    let (mut quiet, mut waited) = (0.0f64, std::time::Instant::now());
    let started = std::time::Instant::now();
    let dt = STEP as f64 / f64::from(rate);
    let mut queued = false;
    // A mix's timed start, and where both decks were the step after B first moved: how far B's point played from
    // A's is logged once a second step gives both speeds.
    let mut timed: Option<(crate::flow::timing::Start, Option<[f64; 2]>)> = None;
    while t < total {
        s.tick();
        // The rest are queued once the first plays, as a user queues songs while one plays: queued while it
        // still loads, each would be put on its deck in its place.
        if !queued && s.telemetry.decks.iter().any(|d| d.playing) {
            for &i in line_up[1..].iter().filter(|_| !pool) {
                s.listen_enqueue(Target::ListenSong(i as _));
            }
            s.listen.radio = false;
            queued = true;
        }
        // While a song loads or a plan is made, the set stands still: the phone plays on meanwhile, but its load
        // is quicker than this machine's whole decode under the harness; the wait is capped.
        let busy = s.decks.iter().any(|d| d.loading) || s.flow_asking.is_some();
        if busy && waited.elapsed() < std::time::Duration::from_secs(30) {
            std::thread::sleep(std::time::Duration::from_millis(2));
            continue;
        }
        waited = std::time::Instant::now();
        let buf = djsugar_engine::offline::run(STEP);
        let ch = djsugar_engine::offline::CHANNELS;
        for f in buf.chunks_exact(ch) {
            master.frame(&f[..2])?;
            let taps: Vec<f32> = (0..DECKS).map(|d| (f[6 + 2 * d] + f[7 + 2 * d]) * 0.5).collect();
            decks.frame(&taps)?;
        }
        frames += (buf.len() / ch) as u64;
        t = frames as f64 / f64::from(rate);
        crate::clock::pass(std::time::Duration::from_secs_f64(dt));
        for (d, was) in seen.iter_mut().enumerate() {
            let now = song(&s, d);
            if now.is_some() && now != *was {
                let mut v = now.clone().unwrap_or_default();
                v["t"] = json!(t);
                line(&mut songs, &v);
                *was = now;
            }
        }
        // The ride's lanes as they are sent: how many, the changes they make and how many play at once.
        let ride = s.flow_ride.as_ref().map(|r| (r.deck, r.lanes, r.moves, r.busy.len()));
        if ride.is_some_and(|r| Some(r.1) != rode) {
            let (deck, lanes, moves, at_once) = ride.unwrap_or_default();
            rode = Some(lanes);
            line(
                &mut plans,
                &json!({"event": "ride", "t": t, "deck": deck, "lanes": lanes, "moves": moves, "at_once": at_once}),
            );
        }
        // Each plan as it comes back from the planner, made or made again.
        if let Some((x, y, p)) = &s.flow_plan
            && planned != Some((*x, *y, p.out_at.to_bits(), p.in_at.to_bits()))
        {
            planned = Some((*x, *y, p.out_at.to_bits(), p.in_at.to_bits()));
            let mut v = plan(p);
            v["t"] = json!(t);
            v["event"] = json!("plan");
            v["id"] = json!(p.id);
            v["pos"] = json!((0..DECKS).map(|d| pos(&s, d)).collect::<Vec<_>>());
            line(&mut plans, &v);
        }
        match (&s.flow, running) {
            (Some(run), None) => {
                running = Some(run.plan.id);
                let mut v = plan(&run.plan);
                v["id"] = json!(run.plan.id);
                v["t"] = json!(t);
                v["event"] = json!("start");
                v["from"] = json!(run.from);
                v["to"] = json!(run.to);
                v["start"] = json!(run.start);
                v["bar_frames"] = json!(run.bar);
                v["pos"] = json!((0..DECKS).map(|d| pos(&s, d)).collect::<Vec<_>>());
                line(&mut plans, &v);
                timed = s.flow_start_at.map(|st| (st, None));
            }
            (None, Some(id)) => {
                running = None;
                let v = json!({"event": "end", "t": t, "id": id, "pos": (0..DECKS).map(|d| pos(&s, d)).collect::<Vec<_>>()});
                line(&mut plans, &v);
            }
            _ => {}
        }
        if let Some((st, was)) = timed {
            let now = [pos(&s, st.from), pos(&s, st.to)];
            match was {
                None if now[1] > st.at + 1e-4 => timed = Some((st, Some(now))),
                Some(w) => {
                    let speed = [0, 1].map(|k| ((now[k] - w[k]) / dt).max(1e-3));
                    let err = (w[1] - st.at) / speed[1] - (w[0] - st.lead) / speed[0];
                    line(
                        &mut plans,
                        &json!({"event": "timed", "t": t, "lead": st.lead, "at": st.at, "a": w[0],
                        "b": w[1], "speed": speed, "err_ms": err * 1000.0}),
                    );
                    eprintln!(
                        "flow_set: B's point {:.3} s played {:+.1} ms from A's {:.3} s",
                        st.at,
                        err * 1e3,
                        st.lead
                    );
                    timed = None;
                }
                None => {}
            }
        }
        let playing: Vec<bool> = (0..DECKS).map(|d| s.telemetry.decks[d].playing).collect();
        let mixer = s.control.as_deref().map(Control::mixer);
        line(
            &mut timeline,
            &json!({
                "t": t,
                "pos": (0..DECKS).map(|d| pos(&s, d)).collect::<Vec<_>>(),
                "play": playing,
                "load": (0..DECKS).map(|d| s.decks[d].load_number).collect::<Vec<_>>(),
                "rate": mixer.map(|m| m.decks.map(|x| x.rate)),
                "vol": mixer.map(|m| m.decks.map(|x| x.volume)),
                "xf": mixer.map(|m| m.crossfader),
                "pregain": (0..DECKS).map(|d| s.ctl(&djsugar_engine::deck_group(d), "pregain")).collect::<Vec<_>>(),
                "eq": (0..DECKS).map(|d| [0, 1, 2].map(|k| { let (g, i) = crate::flow::home::target(d, crate::flow::home::Which::Eq(k)); s.ctl(&g, &i) })).collect::<Vec<_>>(),
                "flow": running,
                "looping": (0..DECKS).map(|d| s.decks[d].loop_range.is_some()).collect::<Vec<_>>(),
                "auto": s.auto.map(|a| a.fade.map(|f| [f.0 as f64, f.1, f.2])),
            }),
        );
        // A song comes round again once the queue ran out: the set is over.
        for d in 0..DECKS {
            if let Some(l) = &s.decks[d].loaded
                && s.telemetry.decks[d].playing
            {
                let key = super::entry_key(&l.entry);
                let load = s.decks[d].load_number;
                match keys_played.iter().find(|k| k.0 == key) {
                    None => {
                        keys_played.push((key, d, load));
                        news = t;
                    }
                    Some(k) if (k.1, k.2) != (d, load) && !replays.contains(&(d, load)) => {
                        // A song heard before plays again on a new load: told, and once the queue is through, the end.
                        replays.push((d, load));
                        line(&mut plans, &json!({"event": "replay", "t": t, "deck": d, "title": &*l.entry.title}));
                        again = keys_played.len() >= files.len();
                    }
                    Some(_) => {}
                }
            }
        }
        quiet = if playing.iter().any(|&p| p) { 0.0 } else { quiet + dt };
        if (t > 30.0 && quiet > 8.0) || again {
            break;
        }
        if t - news > 600.0 {
            eprintln!("flow_set: stuck, no new song for ten minutes at {t:.0} s");
            line(&mut plans, &json!({"event": "stuck", "t": t}));
            break;
        }
        steps += 1;
        if steps.is_multiple_of(500) {
            for w in [&mut timeline, &mut songs, &mut plans] {
                w.flush()?;
            }
        }
    }
    for w in [&mut timeline, &mut songs, &mut plans] {
        w.flush()?;
    }
    master.finish()?;
    decks.finish()?;
    eprintln!(
        "flow_set: {:.0} s of set in {:.0} s, {} songs heard",
        t,
        started.elapsed().as_secs_f64(),
        keys_played.len()
    );
    Ok(())
}

/// Where deck `d` plays, in its song's seconds.
fn pos(s: &State, d: usize) -> f64 {
    let rate = s.decks[d].loaded.as_ref().map_or(44_100.0, |l| f64::from(l.rate.max(1)));
    s.telemetry.decks[d].position / rate
}

#[test]
#[ignore = "plays a whole set of real songs; FLOW_SET names them"]
fn flow_set() {
    let Ok(list) = std::env::var("FLOW_SET") else { return };
    let out = std::env::var("FLOW_SET_OUT").unwrap_or_else(|_| "flow-set-out".into());
    let text = std::fs::read_to_string(&list).expect("FLOW_SET list");
    let files: Vec<PathBuf> =
        text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(PathBuf::from).collect();
    assert!(files.len() >= 2, "a set is two songs or more");
    let pool = std::env::var("FLOW_SET_MODE").is_ok_and(|m| m == "pool");
    play_set(&files, Path::new(&out), pool).expect("the set is written");
}
