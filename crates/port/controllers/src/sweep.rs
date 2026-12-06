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
