//! One project added to another: its channels, strips and patterns after those there, its song after the end.

use super::{Kind, Pattern, Project};

/// Adds `from` to `p`. Its master's strip plays into nothing here, so channels on it play into a strip of their own.
pub fn add(p: &mut Project, from: Project) {
    let (channels, patterns, strips) = (p.channels.len(), p.patterns.len(), p.strips.len());
    let track = p.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
    let bar = p.bar_steps().max(1);
    let end = if p.clips.is_empty() { 0 } else { p.song_steps().div_ceil(bar) * bar };
    let theirs = from.channels.len();
    for mut s in from.strips {
        s.send = s.send.map(|(to, l)| (to + strips, l));
        p.strips.push(s);
    }
    p.strips[strips].name = from.name;
    p.channels.extend(from.channels.into_iter().map(|mut c| {
        c.strip += strips;
        c
    }));
    // Every pattern has a row for every channel, there and here.
    for x in &mut p.patterns {
        x.steps.extend(vec![vec![0; x.len as usize]; theirs]);
        x.notes.extend(vec![Vec::new(); theirs]);
    }
    p.patterns.extend(from.patterns.into_iter().map(|x| Pattern {
        steps: vec![vec![0; x.len as usize]; channels].into_iter().chain(x.steps).collect(),
        notes: vec![Vec::new(); channels].into_iter().chain(x.notes).collect(),
        ..x
    }));
    p.clips.extend(from.clips.into_iter().map(|mut c| {
        (c.at, c.track) = (c.at + end, c.track + track);
        match &mut c.kind {
            Kind::Pattern(i) => *i += patterns,
            Kind::Automation { strip, .. } => *strip += strips,
            _ => {}
        }
        c
    }));
}

#[cfg(test)]
mod tests {
    use super::super::Clip;
    use super::*;

    #[test]
    fn a_project_added_plays_after_the_one_there_as_it_did() {
        let mut p = Project::default();
        let mut q = Project { name: "Other".into(), ..Project::default() };
        q.strips[1].send = Some((3, 0.5));
        q.clips.push(Clip::new(1, 0, 16, Kind::Automation { strip: 2, points: vec![(0.0, 1.0)] }));
        add(&mut p, q);
        assert_eq!((p.channels.len(), p.patterns.len(), p.strips.len(), p.clips.len()), (10, 2, 8, 3));
        assert!(p.patterns.iter().all(|x| x.steps.len() == 10 && x.notes.len() == 10));
        assert!(p.patterns[1].steps[5][0] > 0 && p.patterns[1].steps[0][0] == 0, "their kick is their own channel");
        assert_eq!((p.clips[1].at, p.clips[1].track, &p.clips[1].kind), (16, 1, &Kind::Pattern(1)));
        assert_eq!(p.strips[5].send, Some((7, 0.5)));
        assert_eq!((p.channels[5].strip, p.strips[4].name.as_str()), (5, "Other"));
        assert_eq!(Project::from_json(&p.to_json()).unwrap(), p);
    }
}
