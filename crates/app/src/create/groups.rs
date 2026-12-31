//! Strips held together: a group is a strip the others play into, so its fader, switches and effects work on them
//! all, and it can be folded to stand for them on the screen.

use super::{NOWHERE, Project, Strip};

/// Whether a strip holds a group, and how it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    No,
    Open,
    /// The strips in it are hidden.
    Folded,
}

impl Group {
    pub fn number(self) -> u8 {
        self as u8
    }

    pub fn from_number(n: i64) -> Self {
        match n {
            1 => Group::Open,
            2 => Group::Folded,
            _ => Group::No,
        }
    }
}

impl Project {
    /// The groups strip `i` is in, the nearest first.
    fn groups_of(&self, i: usize) -> Vec<usize> {
        let (mut out, mut at) = (Vec::new(), i);
        // A file made by hand may lead round.
        for _ in 0..self.strips.len() {
            at = match self.strips.get(at).map(|s| s.output) {
                Some(to) if at > 0 && to > 0 && to != NOWHERE => to,
                _ => break,
            };
            if self.strips.get(at).is_some_and(|s| s.group != Group::No) {
                out.push(at);
            }
        }
        out
    }

    /// The nearest group strip `i` is in.
    pub fn group_of(&self, i: usize) -> Option<usize> {
        self.groups_of(i).first().copied()
    }

    /// The strips in group `g`, those of groups inside it too.
    pub fn members(&self, g: usize) -> Vec<usize> {
        (1..self.strips.len()).filter(|&i| self.is_in(i, g)).collect()
    }

    /// Whether strip `i` is in group `g`, or in a group that is.
    pub fn is_in(&self, i: usize, g: usize) -> bool {
        self.groups_of(i).contains(&g)
    }

    /// Whether strip `i` is out of sight in a folded group.
    pub fn is_folded_away(&self, i: usize) -> bool {
        self.groups_of(i).iter().any(|&g| self.strips[g].group == Group::Folded)
    }

    /// The strips `picked` put in a new group called `name`, which stands before them and plays where they played, or
    /// into the master when they went apart; its place. One that plays into another of them stays with that one.
    /// None when none of them can be grouped.
    pub fn group_strips(&mut self, picked: &[usize], name: &str) -> Option<usize> {
        let mut picked: Vec<usize> = picked.iter().copied().filter(|&i| i > 0 && i < self.strips.len()).collect();
        picked.sort_unstable();
        picked.dedup();
        let first = *picked.first()?;
        let tops: Vec<u16> =
            picked.iter().filter(|&&i| !picked.contains(&self.strips[i].output)).map(|&i| self.strips[i].id).collect();
        let ids: Vec<u16> = picked.iter().map(|&i| self.strips[i].id).collect();
        let at = |p: &Project, id: u16| p.strips.iter().position(|s| s.id == id).unwrap_or(0);
        let mut ways = tops.iter().map(|&id| self.strips[at(self, id)].output);
        let way = ways.next().filter(|w| ways.all(|x| x == *w)).unwrap_or(0);
        let colour = self.strips[first].colour;
        let new = self.add_strip(name);
        let g = self.strips[new].id;
        let s = &mut self.strips[new];
        (s.group, s.output, s.colour, s.volume) = (Group::Open, way, colour, 1.0);
        self.move_strip(new, first);
        // Behind it in the order they stood.
        for (n, &id) in ids.iter().enumerate() {
            self.move_strip(at(self, id), first + 1 + n);
        }
        let g = at(self, g);
        for id in tops {
            let i = at(self, id);
            self.strips[i].output = g;
        }
        Some(g)
    }

    /// Group `g` taken apart: what is in it plays where it played, and its own strip goes with its effects.
    pub fn ungroup(&mut self, g: usize) {
        if self.strips.get(g).is_none_or(|s| s.group == Group::No) {
            return;
        }
        let way = self.strips[g].output;
        self.strips.iter_mut().filter(|s| s.output == g).for_each(|s| s.output = way);
        // A channel and a track of sound always play somewhere.
        let on = if way == NOWHERE { 0 } else { way };
        for c in &mut self.channels {
            c.outputs.iter_mut().chain([&mut c.strip]).filter(|to| **to == g).for_each(|to| *to = on);
        }
        self.tracks.iter_mut().filter(|t| t.strip == g).for_each(|t| t.strip = on);
        self.remove_strip(g);
    }

    /// Strip `i` played into group `g` and put after the last in it; false where its sound would come back to it.
    pub fn join_group(&mut self, i: usize, g: usize) -> bool {
        let ready = self.strips.get(g).is_some_and(|s: &Strip| s.group != Group::No);
        if !ready || !self.can_route(i, g) {
            return false;
        }
        let last = self.members(g).into_iter().filter(|&k| k != i).max().unwrap_or(g).max(g);
        self.strips[i].output = g;
        self.move_strip(i, if i < last { last } else { last + 1 });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::SendTo;
    use super::*;

    fn names(p: &Project) -> Vec<&str> {
        p.strips.iter().map(|s| s.name.as_str()).collect()
    }

    fn way(p: &Project, name: &str) -> String {
        let s = p.strips.iter().find(|s| s.name == name).unwrap();
        p.strips.get(s.output).map_or("nowhere".into(), |t| t.name.clone())
    }

    fn five() -> Project {
        let mut p = Project::default();
        p.add_strip("Keys");
        p.add_strip("Pad");
        p
    }

    #[test]
    fn a_group_stands_before_what_is_in_it_and_plays_where_that_played() {
        let mut p = five();
        p.strips[2].sends = vec![SendTo { to: 5, level: 0.5, pre: false }];
        let g = p.group_strips(&[5, 2, 2, 0], "Low").unwrap();
        assert_eq!(names(&p), ["Master", "Drums", "Low", "Bass", "Pad", "FX", "Keys"]);
        assert_eq!((g, p.members(g)), (2, vec![3, 4]));
        assert_eq!((way(&p, "Bass"), way(&p, "Pad"), way(&p, "Low")), ("Low".into(), "Low".into(), "Master".into()));
        assert_eq!(p.strips[3].sends[0].to, 4, "the send still finds the pad");
        assert_eq!(p.channels[4].strip, 3, "the bass plays on into its own strip");
        // A group in a group, folded from the outside.
        let all = p.group_strips(&[2, 6], "All").unwrap();
        assert_eq!(p.members(all).len(), 4);
        p.strips[all].group = Group::Folded;
        assert!(p.members(all).iter().all(|&i| p.is_folded_away(i)) && !p.is_folded_away(all));
        p.track_mut(2).strip = all;
        p.channels[0].outputs = vec![all];
        p.strips[all].output = 1;
        p.ungroup(all);
        assert_eq!((p.track(2).strip, p.channels[0].outputs[0]), (1, 1), "sound and a plugin's outputs go along");
        p.strips.iter_mut().filter(|s| s.output == 1).for_each(|s| s.output = 0);
        assert_eq!(
            (way(&p, "Low"), way(&p, "Keys"), way(&p, "Bass")),
            ("Master".into(), "Master".into(), "Low".into())
        );
        assert!(p.group_strips(&[0], "None").is_none(), "the master is in no group");
    }

    #[test]
    fn groups_that_lead_round_in_a_broken_file_are_walked_to_an_end() {
        let mut p = five();
        (p.strips[2].output, p.strips[3].output) = (3, 2);
        (1..4).for_each(|i| p.strips[i].group = Group::Open);
        assert!(p.is_in(2, 3) && !p.is_in(2, 1) && p.members(1).is_empty());
    }

    #[test]
    fn a_strip_that_plays_into_another_of_the_group_stays_with_it() {
        let mut p = five();
        p.strips[4].output = 5;
        let g = p.group_strips(&[4, 5], "G").unwrap();
        assert_eq!((way(&p, "Keys"), way(&p, "Pad")), ("Pad".into(), "G".into()));
        assert_eq!(p.members(g).len(), 2);
    }

    #[test]
    fn a_strip_joins_a_group_unless_it_would_hear_itself() {
        let mut p = five();
        let g = p.group_strips(&[1, 2], "G").unwrap();
        let fx = p.strips.iter().position(|s| s.name == "FX").unwrap();
        p.strips[g].sends.push(SendTo { to: fx, level: 0.5, pre: false });
        assert!(!p.join_group(fx, g));
        let pad = p.strips.iter().position(|s| s.name == "Pad").unwrap();
        assert!(p.join_group(pad, g));
        assert_eq!(names(&p), ["Master", "G", "Drums", "Bass", "Pad", "FX", "Keys"]);
        assert_eq!(way(&p, "Pad"), "G");
    }
}
