//! Every bundled MIDI mapping against the engine's own controls: a control a mapping names that the engine lacks is a
//! fader, knob or light that does nothing.

use crate::host::Host;
use crate::mapping::{Mapping, Options};
use djsugar_control::ControlRegistry;
use std::collections::BTreeMap;

#[test]
#[ignore = "a report: run with --ignored"]
fn controls_the_mappings_name() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../res/controllers");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".midi.xml"))
        .collect();
    paths.sort();
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let (mut named, mut lacking) = (0, 0);
    for p in &paths {
        let Ok(m) = Mapping::load(p) else { continue };
        let reg = ControlRegistry::new();
        djsugar_engine::create_controls(&reg);
        let host = Host::new(reg.clone(), "sweep".into());
        let mut wanted: Vec<(String, String)> = m
            .inputs
            .values()
            .flatten()
            .filter(|i| i.action.is_none() && !i.options.has(Options::SCRIPT) && !i.key.is_empty())
            .map(|i| (i.group.clone(), i.key.clone()))
            .chain(m.outputs.iter().map(|o| (o.group.clone(), o.key.clone())))
            .collect();
        wanted.sort();
        wanted.dedup();
        for (g, k) in wanted {
            named += 1;
            let before = reg.get(&g, &k).is_some();
            let _ = host.resolve(&g, &k);
            // Library and app controls are made by the app, not the engine.
            let app = crate::host::app_made(&k)
                || g.starts_with("[Library]")
                || g.starts_with("[Playlist]")
                || g.starts_with("[Skin]");
            let made =
                !before && !app && reg.get(&g, &k).is_some_and(|h| h.behavior() == djsugar_control::Behavior::Free);
            if made {
                lacking += 1;
                missing.entry(format!("{g},{k}")).or_default().push(m.name.clone());
            }
        }
    }
    let mut by_use: Vec<_> = missing.into_iter().collect();
    by_use.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    println!("{} mappings, {named} controls named, {lacking} missing", paths.len());
    for (k, v) in by_use {
        println!("{:4} {k}  ({})", v.len(), v.iter().take(3).cloned().collect::<Vec<_>>().join("; "));
    }
}

/// Every bundled MIDI mapping played as a DJ would: each button pressed and let go, each knob and fader swept, each
/// wheel turned both ways, twice over with every shift-like button held. What a script throws, what freezes, what
/// it asks of the engine that isn't there, is written to `target/controller-sweep.txt`.
#[test]
#[ignore = "a report: run with --ignored"]
fn plays_every_control() {
    use crate::controller::Controller;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../res/controllers");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".midi.xml"))
        .collect();
    paths.sort();
    let only = std::env::var("SWEEP_ONLY").ok();
    paths.retain(|p| only.as_deref().is_none_or(|o| p.to_string_lossy().contains(o)));
    let results: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let paths = Arc::new(paths);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get());
    let mut handles = Vec::new();
    for _ in 0..workers {
        let (results, next, paths) = (results.clone(), next.clone(), paths.clone());
        handles.push(std::thread::spawn(move || {
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(p) = paths.get(i) else { break };
                let file = p.file_name().unwrap().to_string_lossy().into_owned();
                let (tx, rx) = std::sync::mpsc::channel();
                let path = p.clone();
                // A mapping is played on a thread of its own: one that hangs is reported, not waited for.
                let _ = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
                    let r = std::panic::catch_unwind(|| play(&path));
                    let _ = tx.send(r.unwrap_or_else(|e| {
                        let why = e
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                        format!("PANIC {}", why.unwrap_or_default())
                    }));
                });
                let verdict = rx.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|_| "HANG over 60 s".into());
                results.lock().unwrap().push((file, verdict));
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }

    fn play(path: &std::path::Path) -> String {
        let Ok(m) = Mapping::load(path) else { return "does not load".into() };
        let reg = ControlRegistry::new();
        djsugar_engine::create_controls(&reg);
        let before: std::collections::HashSet<_> = reg.keys().into_iter().collect();
        let mut keys: Vec<(u8, u8)> = m.inputs.keys().copied().collect();
        keys.sort();
        let shifts: Vec<(u8, u8)> = m
            .inputs
            .iter()
            .filter(|(_, v)| {
                v.iter().any(|i| format!("{} {} {}", i.key, i.group, i.description).to_lowercase().contains("shift"))
            })
            .map(|(k, _)| *k)
            .filter(|k| k.0 & 0xF0 == 0x90 || k.0 & 0xF0 == 0x80)
            .collect();
        let mut c = match Controller::new(&m.name, m.clone(), reg.clone()) {
            Ok(c) => c,
            Err(e) => return format!("does not start: {e}"),
        };
        // SWEEP_EVAL=<code> runs in the started mapping, to look inside it.
        if let Ok(code) = std::env::var("SWEEP_EVAL") {
            c.eval(&code);
        }
        let started = Instant::now();
        let mut sent = 0usize;
        let mut step = |c: &mut Controller, msg: &[u8]| {
            c.receive(msg);
            c.poll(Instant::now());
            sent += c.take_output().len();
        };
        for round in 0..2 {
            // The second time over, shift (or what holds like it) is down.
            if round == 1 {
                for s in &shifts {
                    step(&mut c, &[s.0 & 0x0F | 0x90, s.1, 0x7F]);
                }
            }
            for &(status, number) in &keys {
                match status & 0xF0 {
                    0x80 | 0x90 => {
                        if shifts.contains(&(status, number)) {
                            continue;
                        }
                        let on = status & 0x0F | 0x90;
                        step(&mut c, &[on, number, 0x7F]);
                        step(&mut c, &[on, number, 0x00]);
                        step(&mut c, &[status & 0x0F | 0x80, number, 0x00]);
                    }
                    0xB0 | 0xA0 => {
                        for v in [0u8, 32, 64, 96, 127, 1, 1, 127, 127, 65, 63, 64] {
                            step(&mut c, &[status, number, v]);
                        }
                    }
                    0xE0 => {
                        for (l, h) in [(0u8, 0u8), (0, 64), (127, 127), (0, 64)] {
                            step(&mut c, &[status, l, h]);
                        }
                    }
                    0xC0 | 0xD0 => step(&mut c, &[status, number]),
                    _ => step(&mut c, &[status, number, 0x7F]),
                }
            }
            if round == 1 {
                for s in &shifts {
                    step(&mut c, &[s.0 & 0x0F | 0x90, s.1, 0x00]);
                }
            }
        }
        // Timers the presses set go off.
        let end = Instant::now() + Duration::from_millis(600);
        while Instant::now() < end {
            c.poll(Instant::now());
            sent += c.take_output().len();
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut made: Vec<String> = reg
            .keys()
            .into_iter()
            .filter(|k| !before.contains(k))
            .filter(|k| {
                !crate::host::app_made(&k.item)
                    && !k.group.starts_with("[Library]")
                    && !k.group.starts_with("[Playlist]")
                    && !k.group.starts_with("[Skin]")
                    && !matches!(k.item.as_str(), "false" | "true" | "undefined" | "null" | "")
                    && !k.group.is_empty()
                    && reg.get(&k.group, &k.item).is_some_and(|h| h.behavior() == djsugar_control::Behavior::Free)
            })
            .map(|k| format!("{},{}", k.group, k.item))
            .collect();
        made.sort();
        let mut errors = c.errors();
        errors.dedup();
        let secs = started.elapsed().as_secs_f32();
        let mut out = format!("{} inputs, {} lights sent, {secs:.1} s", keys.len(), sent);
        if !errors.is_empty() {
            out += &format!(
                "\n    ERRORS {}: {}",
                errors.len(),
                errors.iter().take(6).map(|e| e.replace('\n', " ")).collect::<Vec<_>>().join(" | ")
            );
        }
        if !made.is_empty() {
            out += &format!("\n    MISSING {}: {}", made.len(), made.join(" "));
        }
        out
    }

    let mut all = results.lock().unwrap().clone();
    all.sort();
    let bad = all
        .iter()
        .filter(|r| {
            r.1.contains("ERRORS") || r.1.starts_with("PANIC") || r.1.starts_with("HANG") || r.1.starts_with("does")
        })
        .count();
    let missing = all.iter().filter(|r| r.1.contains("MISSING")).count();
    let mut text =
        format!("{} mappings: {bad} with errors, {missing} asking for controls the engine lacks\n", all.len());
    for (f, v) in &all {
        text += &format!("{f}: {v}\n");
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/controller-sweep.txt");
    std::fs::write(&out, &text).unwrap();
    println!("{}", text.lines().next().unwrap_or_default());
}
