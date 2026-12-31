//! One project added to another: its channels, strips and patterns after those there, its song after the end.

use djsugar_controllers::learn::Binding;
use djsugar_studio::param::Slot;

use super::devices::To;
use super::knobs::of_channel;
use super::links::Tie;
use super::{Ear, Kind, NOWHERE, Pattern, Project, TEMPO, Track};

/// Adds `from` to `p`. Its master's strip plays into nothing here, so channels on it play into a strip of their own.
pub fn add(p: &mut Project, from: Project) {
    let (channels, patterns, strips) = (p.channels.len(), p.patterns.len(), p.strips.len());
    let track = p.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
    let bar = p.bar_steps().max(1);
    let end = if p.clips.is_empty() { 0 } else { p.song_steps().div_ceil(bar) * bar };
    let theirs = from.channels.len();
    let plugins = p.plugins.len() as u16;
    let ids: Vec<u16> = from.channels.iter().map(|c| c.id).collect();
    p.plugins.extend(from.plugins);
    // Their sounds and strips are new here, whatever they were known by there.
    p.strips.extend(from.strips.into_iter().map(|mut s| {
        s.id = 0;
        s.sends.iter_mut().for_each(|x| x.to += strips);
        s.output = if matches!(s.output, 0 | NOWHERE) { s.output } else { s.output + strips };
        let at = |e: Ear| e.moved(|c| Some(c + channels), |s| Some(s + strips));
        s.followers.retain_mut(|f| at(f.from).map(|e| f.from = e).is_some());
        for i in &mut s.inserts {
            (i.key, i.plugin) = (i.key.and_then(at), i.plugin.map(|n| n + plugins));
        }
        s
    }));
    // What played into their master plays into the strip it has become, and that into the master here.
    for s in &mut p.strips[strips + 1..] {
        s.output = if s.output == 0 { strips } else { s.output };
    }
    p.strips[strips].name = from.name;
    p.channels.extend(from.channels.into_iter().map(|mut c| {
        (c.id, c.strip) = (0, c.strip + strips);
        c.layers.iter_mut().for_each(|l| *l += channels);
        c.pad_strips(|s| Some(s + strips));
        c
    }));
    p.give_ids();
    // Keyboards and controls set up there are here, but for those this song has a use of its own for.
    let ours: Vec<String> = p.zones.iter().map(|z| z.device.clone()).collect();
    for mut z in from.zones.into_iter().filter(|z| !ours.contains(&z.device)) {
        if let To::Channel(id) = z.to {
            let at = ids.iter().position(|x| *x == id);
            z.to = at.map_or(To::Open, |c| To::Channel(p.channels[channels + c].id));
        }
        p.zones.push(z);
    }
    let used: Vec<Binding> = p.ties.iter().filter_map(|l| Binding::parse(l)).collect();
    for line in from.ties {
        let Some(mut b) = Binding::parse(&line) else { continue };
        // A device of no name is any.
        let meets = |x: &Binding| x.port == b.port || x.port.is_empty() || b.port.is_empty();
        let taken = used.iter().any(|x| x.source == b.source && meets(x));
        let Some(Tie::Knob(mut id)) = Tie::parse(&b.param).filter(|t| !taken && t.of_one_song()) else { continue };
        id.strip += if id.slot == Slot::Source { channels } else { strips } as u16;
        b.param = Tie::Knob(id).key();
        p.ties.push(b.line());
    }
    // Every pattern has a row for every channel, there and here.
    for x in &mut p.patterns {
        let n = channels + theirs;
        x.steps.resize(n, vec![0; x.len as usize]);
        x.notes.resize(n, Vec::new());
        x.hits.resize(n, Vec::new());
        x.loops.resize(n, 0);
    }
    p.patterns.extend(from.patterns.into_iter().map(|x| {
        let mut y = Pattern::new(x.name.clone(), channels, x.len);
        y.steps.extend(x.steps);
        y.notes.extend(x.notes);
        y.hits.extend(x.hits);
        y.loops.extend(x.loops);
        y.colour = x.colour;
        y
    }));
    for (i, t) in from.tracks.into_iter().enumerate() {
        *p.track_mut(track + i) = Track { strip: t.strip + strips, ..t };
    }
    p.clips.extend(from.clips.into_iter().filter_map(|mut c| {
        (c.at, c.track) = (c.at + end, c.track + track);
        match &mut c.kind {
            Kind::Pattern(i) => *i += patterns,
            // The tempo is this song's own to ride.
            Kind::Automation { param, .. } if *param == TEMPO => return None,
            Kind::Automation { param, .. } => {
                param.strip += if of_channel(*param) { channels } else { strips } as u16;
            }
            _ => {}
        }
        Some(c)
    }));
}

#[cfg(test)]
mod tests {
    use djsugar_studio::param::{ParamId, STRIP_GAIN, Slot};

    use super::super::devices::Zone;
    use super::super::{Clip, Insert, Point, SendTo, Sound};
    use super::*;

    #[test]
    fn a_project_added_plays_after_the_one_there_as_it_did() {
        let mut p = Project::default();
        let mut q = Project { name: "Other".into(), ..Project::default() };
        q.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        q.strips[2].inserts[0] = Insert { key: Some(Ear::Channel(0)), ..Insert::new(6) };
        q.channels[0].layers = vec![1];
        let mut kit = super::super::pads::Kit::drums();
        kit.pads[2].strip = Some(3);
        q.channels[3].sound = Sound::Kit(kit);
        let ride = |param| Kind::Automation { param, points: vec![Point::new(0.0, 1.0)] };
        q.clips.push(Clip::new(1, 0, 16, ride(ParamId::new(2, Slot::Strip, STRIP_GAIN))));
        q.clips.push(Clip::new(2, 0, 16, ride(TEMPO)));
        let tie = |id: ParamId, cc: u8| format!("{}\tcc 0 {cc}\tabsolute\t0\t1\t0\tBox", id.pack());
        q.ties = vec![tie(ParamId::new(4, Slot::Source, 9), 1), tie(ParamId::new(2, Slot::Strip, 0), 2)];
        q.ties.push(tie(ParamId::new(3, Slot::Source, 9), 1));
        // This song has the second from any device.
        p.ties = vec![tie(ParamId::new(1, Slot::Strip, 0), 2).replace("Box", "")];
        q.zones = vec![Zone { to: To::Channel(q.channels[4].id), ..Zone::new("Keys") }, Zone::new("Pads")];
        p.zones = vec![Zone::new("Pads")];
        add(&mut p, q);
        let theirs = tie(ParamId::new(9, Slot::Source, 9), 1);
        let both = tie(ParamId::new(8, Slot::Source, 9), 1);
        assert_eq!(p.ties[1..], [theirs, both], "a control this song has a use for keeps it");
        assert_eq!((p.zones.len(), p.zones[1].to), (2, To::Channel(p.channels[9].id)));
        assert_eq!((p.channels.len(), p.patterns.len(), p.strips.len(), p.clips.len()), (10, 2, 8, 3));
        assert!(p.patterns.iter().all(|x| x.steps.len() == 10 && x.notes.len() == 10));
        assert!(p.patterns[1].steps[5][0] > 0 && p.patterns[1].steps[0][0] == 0, "their kick is their own channel");
        assert_eq!((p.clips[1].at, p.clips[1].track, &p.clips[1].kind), (16, 1, &Kind::Pattern(1)));
        assert_eq!((p.strips[5].sends[0].to, p.strips[5].output, p.strips[4].output), (7, 4, 0));
        assert_eq!((p.strips[6].inserts[0].key, &p.channels[5].layers[..]), (Some(Ear::Channel(5)), &[6][..]));
        assert_eq!(p.clips[2].kind, ride(ParamId::new(6, Slot::Strip, STRIP_GAIN)));
        assert_eq!((p.channels[5].strip, p.strips[4].name.as_str()), (5, "Other"));
        let Sound::Kit(kit) = &p.channels[8].sound else { panic!("pads") };
        assert_eq!(kit.pads[2].strip, Some(7), "a pad's strip is still its own");
        assert_eq!(Project::from_json(&p.to_json()).unwrap(), p);
    }
}
