//! Several of the rack's channels chosen at once and what is done to them all: coloured, routed, grouped, muted,
//! cloned, moved and removed together. And which channels the rack shows: all, those of a kind, or a group.

use djsugar_studio::instrument::Kind as Inst;
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::rack::{Leaf, Page, Rk};
use super::{BODY, Cr, Create, Grab, MIXER, Named, SMALL, SUGAR, TOUCH, hit, kit, say};
use crate::create::{CHANNEL_PAN, CHANNEL_PITCH, CHANNEL_VOLUME, COLOURS, Channel, Project, Sound, look};
use crate::state::{Key, Mods, State, Target};

/// The points a finger moves along a channel's route from one strip to the next.
const PER_STRIP: f32 = 14.0;

/// The channels the rack shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    /// Those the open pattern plays, by themselves or under another.
    Playing,
    Drums,
    Synths,
    Samples,
    /// Plugins and synths on a MIDI port.
    Outside,
    /// Those in no group.
    Loose,
    Group(String),
}

impl Show {
    fn name(&self) -> &str {
        match self {
            Show::All => "All",
            Show::Playing => "In this pattern",
            Show::Drums => "Drums",
            Show::Synths => "Synths",
            Show::Samples => "Samples",
            Show::Outside => "Plugins and gear",
            Show::Loose => "In no group",
            Show::Group(name) => name,
        }
    }

    /// Whether channel `c` of `p` is one of them, with pattern `pattern` open.
    fn has(&self, p: &Project, pattern: usize, c: usize) -> bool {
        let ch = &p.channels[c];
        match self {
            Show::All => true,
            Show::Playing => {
                let plays = |k: usize| p.patterns.get(pattern).is_some_and(|q| !q.is_empty(k));
                plays(c) || p.channels.iter().enumerate().any(|(k, o)| o.layers.contains(&c) && plays(k))
            }
            Show::Drums | Show::Synths | Show::Samples | Show::Outside => *self == Show::kind(ch),
            Show::Loose => ch.group.is_empty(),
            Show::Group(name) => ch.group == *name,
        }
    }

    /// The kind `ch` is of.
    fn kind(ch: &Channel) -> Show {
        match &ch.sound {
            Sound::Plugin(_) | Sound::Midi(_) => Show::Outside,
            Sound::Sample(..) | Sound::Multi(..) => Show::Samples,
            Sound::Kit(_) | Sound::Drum(_) => Show::Drums,
            _ => match ch.spec().map(|s| s.kind) {
                Some(Inst::Drums | Inst::Drum) => Show::Drums,
                _ => Show::Synths,
            },
        }
    }
}

/// The groups channels are in, each once, in the order they come.
pub(super) fn groups(p: &Project) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for g in p.channels.iter().map(|c| &c.group).filter(|g| !g.is_empty()) {
        if !out.contains(g) {
            out.push(g.clone());
        }
    }
    out
}

/// What of the rack is chosen and shown.
#[derive(Debug, Default)]
pub struct Picks {
    /// The channels chosen besides the open one, by the ids they keep as they move about.
    also: Vec<u16>,
    /// A tap on a name chooses it, or leaves it out.
    pub(super) many: bool,
    /// The keys held as a name was pressed.
    mods: Mods,
    pub(super) show: Show,
    /// The channels listed since `show` was asked for with this pattern open, by id: one that is no longer of them
    /// stays until it is asked again, so that no row moves away under a finger.
    stay: (Show, usize, Vec<u16>),
    /// Where the chosen channels' same knob stood when one of them was taken, by id.
    from: Vec<(u16, f32)>,
    /// The strip a channel's route is dragged from, and whether it was changed yet.
    route: Option<(usize, usize, bool)>,
}

impl Picks {
    /// The list of what is shown is made afresh: the patterns changed places.
    pub(super) fn list_again(&mut self) {
        self.stay.2.clear();
    }

    /// Only the open channel is chosen again.
    pub(super) fn leave(&mut self) {
        self.also.clear();
    }

    /// Whatever is held is held no more.
    pub(super) fn let_go(&mut self) {
        self.route = None;
        self.from.clear();
    }
}

impl Create {
    /// The channels the rack shows now, in their order; one that shows none shows them all.
    pub(super) fn channels_shown(&mut self, out: &mut Vec<usize>) {
        out.clear();
        let all = 0..self.project.channels.len();
        let picks = &mut self.rack.picks;
        if picks.stay.0 != picks.show || picks.stay.1 != self.pattern {
            picks.stay = (picks.show.clone(), self.pattern, Vec::new());
        }
        let stay = &self.rack.picks.stay.2;
        let has = |c: &usize| {
            stay.contains(&self.project.channels[*c].id) || self.rack.picks.show.has(&self.project, self.pattern, *c)
        };
        // The open channel is always there to be seen, whatever is done to it.
        if all.clone().any(|c| self.rack.picks.show.has(&self.project, self.pattern, c)) {
            out.extend(all.filter(|c| *c == self.channel || has(c)));
            let ids = out.iter().map(|&c| self.project.channels[c].id);
            self.rack.picks.stay.2.clear();
            self.rack.picks.stay.2.extend(ids);
            return;
        }
        // A pattern still empty plays none, and is there to be filled; a group gone is no filter.
        out.extend(all);
        if self.rack.picks.show != Show::Playing {
            self.rack.picks.show = Show::All;
        }
    }

    /// The channels that what is done now is done to, top to bottom: the open one, with those chosen beside it that
    /// are on the screen's list.
    pub(super) fn chosen_channels(&self) -> Vec<usize> {
        let one = vec![self.channel];
        if self.rack.picks.also.is_empty() || !self.is_picked(self.channel) {
            return one;
        }
        let shown = &self.rack.shown;
        (0..self.project.channels.len())
            .filter(|&c| c == self.channel || self.is_picked(c) && (shown.is_empty() || shown.contains(&c)))
            .collect()
    }

    pub(super) fn is_picked(&self, c: usize) -> bool {
        self.project.channels.get(c).is_some_and(|ch| self.rack.picks.also.contains(&ch.id))
    }

    /// Whether channel `c` stands out as one of several chosen.
    pub(super) fn one_of_many(&self, c: usize) -> bool {
        self.rack.picks.also.len() > 1 && self.is_picked(self.channel) && self.is_picked(c)
    }

    /// Chooses `all`, by place.
    fn choose_channels(&mut self, all: impl IntoIterator<Item = usize>) {
        let ids = all.into_iter().filter_map(|c| self.project.channels.get(c)).map(|c| c.id).collect();
        self.rack.picks.also = ids;
    }

    /// A finger down on channel `c`'s name: it opens, unless it is to join those chosen as the finger lifts.
    pub(super) fn channel_press(&mut self, s: &State, c: usize) {
        self.rack.picks.mods = s.wheel_mods;
        if !self.picking() {
            self.channel = c;
        }
        self.grab = Some(Grab::Level(self.scroll[0]));
    }

    fn picking(&self) -> bool {
        let Mods { ctrl, shift, .. } = self.rack.picks.mods;
        self.rack.picks.many || ctrl || shift
    }

    /// Channel `c`'s name tapped: chosen beside the others or left out (Ctrl, or while choosing), with all from the
    /// open one to it (Shift). A plain tap leaves it the only one, and is false.
    pub(super) fn pick_tap(&mut self, c: usize) -> bool {
        if !self.picking() {
            self.rack.picks.also.clear();
            return false;
        }
        if self.rack.picks.mods.shift {
            let shown = &self.rack.shown;
            let at = |c| shown.iter().position(|&k| k == c).unwrap_or(0);
            let (a, z) = (at(self.channel).min(at(c)), at(self.channel).max(at(c)));
            let all = shown.get(a..=z).unwrap_or_default().to_vec();
            self.choose_channels(all);
            return true;
        }
        let mut all = self.chosen_channels();
        match all.iter().position(|&k| k == c) {
            // The last one stays chosen.
            Some(_) if all.len() == 1 => {}
            Some(at) => {
                all.remove(at);
                if c == self.channel {
                    self.channel = all[at.min(all.len() - 1)];
                }
            }
            None => {
                all.push(c);
                self.channel = c;
            }
        }
        self.choose_channels(all);
        true
    }

    /// The keys of choosing; whether `key` is one.
    pub(super) fn pick_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let t = match key {
            Key::Char('a') if m.ctrl => {
                let shown = self.rack.shown.clone();
                self.choose_channels(shown);
                return true;
            }
            Key::Escape if self.rack.picks.many || self.rack.picks.also.len() > 1 => {
                self.rack.picks.many = false;
                self.rack.picks.also.clear();
                return true;
            }
            Key::Char('g') if m.alt => Cr::Rename(Named::Group(self.channel)),
            Key::Char('l') if m.ctrl && m.shift => Cr::Rack(Rk::InARow),
            Key::Char('l') if m.ctrl => Cr::Rack(Rk::EachStrip),
            Key::Char('m') if !m.ctrl => Cr::Rack(Rk::Mute),
            Key::Char('s') if !m.ctrl => Cr::Rack(Rk::Solo),
            Key::Delete if m.ctrl => Cr::RemoveChannel,
            _ => return false,
        };
        self.press(s, t);
        true
    }

    /// The presses that only change what is chosen or shown; whether `t` is one.
    pub(super) fn pick_press(&mut self, t: Rk) -> bool {
        match t {
            Rk::Many => {
                self.rack.picks.many ^= true;
                if !self.rack.picks.many {
                    self.rack.picks.also.clear();
                }
            }
            Rk::Everyone => {
                let shown = self.rack.shown.clone();
                let all = self.chosen_channels().len() == shown.len();
                self.choose_channels(if all { Vec::new() } else { shown });
            }
            Rk::Show(n) => {
                if let Some((show, _)) = self.kinds_shown().into_iter().nth(usize::from(n)) {
                    self.rack.picks.show = show;
                    self.rack.picks.also.clear();
                    self.rack.picks.stay.2.clear();
                    self.scroll[0] = 0.0;
                    let has = |c: &usize| self.rack.picks.show.has(&self.project, self.pattern, *c);
                    if !has(&self.channel) {
                        self.channel = (0..self.project.channels.len()).find(has).unwrap_or(self.channel);
                    }
                    let mut shown = std::mem::take(&mut self.rack.shown);
                    self.channels_shown(&mut shown);
                    self.rack.shown = shown;
                }
            }
            _ => return false,
        }
        true
    }

    /// What is done to every channel chosen, already kept for undo; whether `t` is such a thing.
    pub(super) fn pick_edit(&mut self, s: &mut State, t: Rk) -> bool {
        let all = self.chosen_channels();
        match t {
            Rk::Mute => {
                let to = !self.project.channels[self.channel].mute;
                all.iter().for_each(|&c| self.project.channels[c].mute = to);
            }
            Rk::Solo => {
                let to = !self.project.channels[self.channel].solo;
                all.iter().for_each(|&c| self.project.channels[c].solo = to);
            }
            Rk::Colour(n) => all.iter().for_each(|&c| self.project.channels[c].colour = n),
            Rk::EachColour => {
                // Three places on each time, as `look::hue` walks them, so that neighbours never look alike.
                let most = COLOURS.len() - 1;
                let first = usize::from(self.project.channels[all[0]].colour.max(1)) - 1;
                for (n, &c) in all.iter().enumerate() {
                    self.project.channels[c].colour = ((first + n * 3) % most) as u8 + 1;
                }
            }
            Rk::Strip(to) => all.iter().for_each(|&c| self.project.channels[c].strip = to),
            Rk::NewStrip => {
                let name = match all.len() {
                    1 => self.project.channels[self.channel].name.clone(),
                    _ => match &self.project.channels[self.channel].group {
                        g if g.is_empty() => format!("{} and more", self.project.channels[all[0]].name),
                        g => g.clone(),
                    },
                };
                let to = self.project.free_strip(&name);
                self.project.strips[to].colour = self.project.channels[self.channel].colour;
                all.iter().for_each(|&c| self.project.channels[c].strip = to);
            }
            Rk::EachStrip => {
                for &c in &all {
                    let name = self.project.channels[c].name.clone();
                    let to = self.project.add_strip(&name);
                    self.project.channels[c].strip = to;
                    self.strip_after(c);
                }
                say(s, format!("{} in the mixer", many(all.len(), "strip")));
            }
            Rk::InARow => {
                // From the first one's strip on, past the master; strips there are not yet are made.
                let first = self.project.channels[all[0]].strip.max(1);
                for (to, &c) in (first..).zip(&all) {
                    if to >= self.project.strips.len() {
                        let name = self.project.channels[c].name.clone();
                        self.project.add_strip(&name);
                    }
                    self.project.channels[c].strip = to;
                }
                say(s, format!("Strips {first} to {}", first + all.len() - 1));
            }
            Rk::NameStrip => all.iter().for_each(|&c| self.strip_after(c)),
            Rk::Group(n) => {
                let name = usize::from(n).checked_sub(1).and_then(|k| groups(&self.project).into_iter().nth(k));
                self.put_group(&all, &name.unwrap_or_default());
            }
            Rk::GroupMute(n) => self.group_all(n, |c| &mut c.mute),
            Rk::GroupSolo(n) => self.group_all(n, |c| &mut c.solo),
            Rk::GroupGone(n) => {
                if let Some(g) = groups(&self.project).get(usize::from(n)) {
                    self.name_group(g, "");
                }
            }
            Rk::Clone if all.len() > 1 => {
                // From the last up, so the places of those still to come stay.
                let mut made: Vec<u16> = Vec::new();
                for &c in all.iter().rev() {
                    let copy = self.project.clone_channel(c);
                    made.push(self.project.channels[copy].id);
                }
                self.rack.picks.also = made;
                self.channel = (0..self.project.channels.len()).find(|&c| self.is_picked(c)).unwrap_or(0);
            }
            Rk::Move(by) if all.len() > 1 => self.move_chosen(&all, by),
            _ => return false,
        }
        true
    }

    /// The strip channel `c` plays into takes its name and colour; the master keeps its own.
    fn strip_after(&mut self, c: usize) {
        let ch = &self.project.channels[c];
        if let Some(strip) = self.project.strips.get_mut(ch.strip).filter(|_| ch.strip > 0) {
            strip.name.clone_from(&ch.name);
            strip.colour = ch.colour;
        }
    }

    /// Turns a switch of every channel of group `n` on, or off when all have it on.
    fn group_all(&mut self, n: u8, of: fn(&mut Channel) -> &mut bool) {
        let Some(name) = groups(&self.project).into_iter().nth(usize::from(n)) else { return };
        let mut group: Vec<&mut bool> = self.project.channels.iter_mut().filter(|c| c.group == name).map(of).collect();
        let to = !group.iter().all(|on| **on);
        group.iter_mut().for_each(|on| **on = to);
    }

    fn put_group(&mut self, all: &[usize], name: &str) {
        all.iter().for_each(|&c| name.clone_into(&mut self.project.channels[c].group));
    }

    /// Group `from` called `to` from now on, or no group when that is empty.
    pub(super) fn name_group(&mut self, from: &str, to: &str) {
        for c in self.project.channels.iter_mut().filter(|c| c.group == from) {
            to.clone_into(&mut c.group);
        }
        if self.rack.picks.show == Show::Group(from.to_owned()) {
            self.rack.picks.show = if to.is_empty() { Show::All } else { Show::Group(to.to_owned()) };
        }
    }

    /// A new name typed for the `n`th group.
    pub(super) fn crowd_typed(&mut self, n: u8, name: &str) {
        if let Some(from) = groups(&self.project).get(usize::from(n)) {
            self.name_group(from, name);
        }
    }

    /// A group's name typed on channel `c`: all those chosen with it go in.
    pub(super) fn group_typed(&mut self, c: usize, name: &str) {
        let all = self.chosen_channels();
        self.put_group(if all.contains(&c) { &all } else { std::slice::from_ref(&c) }, name);
    }

    /// The chosen channels one place up or down among those shown, together; at the end they stay.
    fn move_chosen(&mut self, all: &[usize], by: i8) {
        let shown = &self.rack.shown;
        let end = if by < 0 { shown.first() } else { shown.last() };
        if end.is_none_or(|c| all.contains(c)) {
            return;
        }
        let open = self.project.channels[self.channel].id;
        let mut ids: Vec<u16> = all.iter().map(|&c| self.project.channels[c].id).collect();
        if by > 0 {
            ids.reverse();
        }
        let places: Vec<u16> = shown.iter().map(|&c| self.project.channels[c].id).collect();
        let at = |p: &Project, id: u16| p.channels.iter().position(|c| c.id == id);
        let mut order = places;
        for id in ids {
            let Some(k) = order.iter().position(|&x| x == id) else { continue };
            let Some(to) = k.checked_add_signed(isize::from(by)).filter(|&to| to < order.len()) else { continue };
            if let (Some(from), Some(there)) = (at(&self.project, id), at(&self.project, order[to])) {
                self.project.move_channel(from, there);
                order.swap(k, to);
            }
        }
        self.channel = at(&self.project, open).unwrap_or(self.channel);
    }

    /// Takes the chosen channels away with all they play; one always stays.
    pub(super) fn remove_channels(&mut self) {
        let all = self.chosen_channels();
        self.edit();
        // The next one of those on the screen's list is open then, or the last before them.
        let mut left = self.rack.shown.iter().filter(|c| !all.contains(c));
        let next = left.clone().find(|&&c| c > all[0]).or(left.next_back());
        let next = next.and_then(|&c| self.project.channels.get(c)).map(|c| c.id);
        for &c in all.iter().rev() {
            self.project.remove_channel(c);
        }
        let at = next.and_then(|id| self.project.channels.iter().position(|c| c.id == id));
        self.channel = at.unwrap_or(all[0]);
        self.rack.picks.also.clear();
        self.clamp();
    }

    /// A knob of a chosen channel is taken: the others' are to go along.
    pub(super) fn pick_turn(&mut self, id: ParamId) {
        self.rack.picks.from.clear();
        let c = usize::from(id.strip);
        let shared = id.slot == Slot::Source && [CHANNEL_VOLUME, CHANNEL_PAN, CHANNEL_PITCH].contains(&id.index);
        if !shared || !self.one_of_many(c) {
            return;
        }
        // The one held first: the rest move by what it does.
        let mut all = self.chosen_channels();
        all.sort_by_key(|&k| k != c);
        let of = |k: usize| self.project.learned(ParamId { strip: k as u16, ..id });
        self.rack.picks.from = all.into_iter().filter_map(|k| Some((self.project.channels[k].id, of(k)?))).collect();
    }

    /// The knob `id` moved: those taken with it move as far from where they were.
    pub(super) fn pick_turned(&mut self, id: ParamId) {
        let from = std::mem::take(&mut self.rack.picks.from);
        if let (Some(now), Some(&(_, was))) = (self.project.learned(id), from.first()) {
            for &(other, at) in &from[1..] {
                if let Some(k) = self.project.channels.iter().position(|c| c.id == other) {
                    let id = ParamId { strip: k as u16, ..id };
                    self.project.set_learned(id, (at + now - was).clamp(0.0, 1.0));
                }
            }
        }
        self.rack.picks.from = from;
    }

    /// The knob `id` was put back where it starts, and so are the same of those chosen with its channel.
    pub(super) fn pick_back(&mut self, id: ParamId) {
        self.pick_turn(id);
        let u = self.project.start(id);
        for (other, _) in std::mem::take(&mut self.rack.picks.from) {
            if let Some(k) = self.project.channels.iter().position(|c| c.id == other) {
                self.project.set_learned(ParamId { strip: k as u16, ..id }, u);
            }
        }
    }

    /// A finger down on channel `c`'s route: dragged up or down it goes to another strip, tapped the strips open.
    pub(super) fn route_press(&mut self, c: usize) {
        self.rack.picks.route = Some((c, self.project.channels[c].strip, false));
    }

    /// The route dragged; whether one is held.
    pub(super) fn route_drag(&mut self, dy: f32) -> bool {
        let Some((c, from, changed)) = self.rack.picks.route else { return false };
        let last = self.project.strips.len() - 1;
        let to = (from as f32 - (dy / PER_STRIP).round()).clamp(0.0, last as f32) as usize;
        if to == self.project.channels[c].strip {
            return true;
        }
        if !changed {
            self.edit();
            self.rack.picks.route = Some((c, from, true));
        }
        let all = if self.one_of_many(c) { self.chosen_channels() } else { vec![c] };
        all.into_iter().for_each(|c| self.project.channels[c].strip = to);
        true
    }

    /// The route let go; whether one was held.
    pub(super) fn route_release(&mut self, still: bool) -> bool {
        let Some((c, _, changed)) = self.rack.picks.route.take() else { return false };
        if still && !changed {
            if !self.one_of_many(c) {
                self.rack.picks.also.clear();
                self.channel = c;
            }
            self.rack_open(Page::Channel);
        }
        true
    }

    /// Channel `c`'s strip shown in the mixer.
    pub(super) fn route_show(&mut self, c: usize) {
        self.rack.picks.route = None;
        (self.desk.strip, self.section) = (self.project.channels[c].strip, MIXER);
    }

    /// What the rack can show, with how many channels each has: all, then the kinds and groups there are.
    fn kinds_shown(&self) -> Vec<(Show, usize)> {
        let p = &self.project;
        let count = |show: &Show| (0..p.channels.len()).filter(|&c| show.has(p, self.pattern, c)).count();
        let kinds = [Show::Playing, Show::Drums, Show::Synths, Show::Samples, Show::Outside];
        let named = groups(p);
        let loose = (!named.is_empty()).then_some(Show::Loose);
        let all = kinds.into_iter().chain(loose).chain(named.into_iter().map(Show::Group));
        let mut out = vec![(Show::All, p.channels.len())];
        out.extend(all.map(|show| (count(&show), show)).filter(|x| x.0 > 0).map(|(n, show)| (show, n)));
        out
    }

    /// The word on the button that opens the list of what is shown.
    pub(super) fn show_name(&self) -> &str {
        match &self.rack.picks.show {
            Show::All => "Filter",
            Show::Playing => "Playing",
            Show::Outside => "Outside",
            Show::Loose => "Loose",
            show => show.name(),
        }
    }

    /// The page of what the rack shows: everything, the kinds of channel there are and the groups, each group with
    /// its mute and solo, a new name and an end.
    pub(super) fn show_page(&self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let rk = |t| Target::Create(Cr::Rack(t));
        let mut group = 0u8;
        for (n, (show, count)) in self.kinds_shown().into_iter().enumerate() {
            let n = n as u8;
            if n == 0 {
                f.title(p, "Show in the rack");
            }
            let own = matches!(show, Show::Group(_));
            if own && group == 0 {
                f.title(p, "Groups");
            }
            let w = f.width();
            let place = f.place(w, TOUCH);
            let of = group;
            group += u8::from(own);
            let Some(b) = place else { continue };
            let tools = if own { 4.0 * TOUCH } else { 0.0 };
            let r = Rect::new(b.x, b.y, b.w - tools, b.h);
            let t = rk(Rk::Show(n));
            kit::row(p, s, r, show == self.rack.picks.show, t);
            let word = many(count, "channel");
            let ww = p.text_width(SMALL, &word);
            let name = self.named(Named::Crowd(of), show.name());
            let name = if own { &*name } else { show.name() };
            p.text_in(r.x + kit::S3, r.y + 28.5, r.w - ww - 2.0 * kit::S4 - kit::S2, BODY, name);
            p.text(r.x + r.w - ww - kit::S3, r.y + 28.0, SMALL, &word);
            hit(s, r, t);
            if !own {
                continue;
            }
            let on = |of: fn(&Channel) -> bool| self.project.channels.iter().filter(|c| c.group == show.name()).all(of);
            let lit = |on: bool, tint: u32| if on { kit::Look::Main(tint) } else { kit::Look::Plain };
            let at = |k: f32| Rect::new(r.x + r.w + k * TOUCH + 2.0, b.y + 2.0, TOUCH - 4.0, TOUCH - 4.0);
            kit::button(p, s, at(0.0), "M", lit(on(|c| c.mute), kit::REC), rk(Rk::GroupMute(of)));
            kit::button(p, s, at(1.0), "S", lit(on(|c| c.solo), kit::AUTO), rk(Rk::GroupSolo(of)));
            let pen = Target::Create(Cr::Rename(Named::Crowd(of)));
            kit::icon_button(p, s, at(2.0), kit::Icon::Pencil, kit::Look::Quiet, pen);
            kit::icon_button(p, s, at(3.0), kit::Icon::Close, kit::Look::Quiet, rk(Rk::GroupGone(of)));
        }
        if group == 0 {
            f.title(p, "Channels can go in groups");
            let w = f.width();
            if let Some(b) = f.place(w, 20.0) {
                p.text_in(b.x + kit::S1, b.y + 12.0, b.w, SMALL, "Choose some, then name a group for them.");
            }
            f.chip(p, s, "Choose channels", self.rack.picks.many, Cr::Rack(Rk::Many));
            f.chip(p, s, "New group", false, Cr::Rename(Named::Group(self.channel)));
        }
    }

    /// The top of the channel's page while several are chosen, and the switch that chooses more.
    pub(super) fn pick_title(&self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let all = self.chosen_channels();
        match all.len() {
            1 => {
                let ch = &self.project.channels[self.channel];
                f.title(p, &self.named(Named::Channel(self.channel), &ch.name));
            }
            n => f.title(p, &format!("{n} channels, all changed together")),
        }
        let ch = &self.project.channels[self.channel];
        f.chip(p, s, "Mute", ch.mute, Cr::Rack(Rk::Mute));
        f.chip(p, s, "Solo", ch.solo, Cr::Rack(Rk::Solo));
        f.chip(p, s, "Choose more", self.rack.picks.many, Cr::Rack(Rk::Many));
        f.chip(p, s, "All shown", all.len() == self.rack.shown.len(), Cr::Rack(Rk::Everyone));
        f.line();
    }

    /// A chosen channel's ring in the rack, and while choosing, the empty one of those that are not.
    pub(super) fn pick_ring(&self, p: &mut Painter, r: Rect, c: usize) {
        if self.one_of_many(c) {
            p.outlined(r.x, r.y, r.w, r.h, kit::R2, 0, 1.5, look::HEAD);
        } else if self.rack.picks.many && c != self.channel {
            p.outlined(r.x, r.y, r.w, r.h, kit::R2, 0, 1.0, kit::TEXT3);
        }
    }

    /// Channel `c`'s way into the mixer in `r`: its strip's number, over its name.
    pub(super) fn route_button(&self, p: &mut Painter, s: &mut State, r: Rect, c: usize, line: &mut String) {
        use std::fmt::Write as _;
        let t = Target::Create(Cr::Route(c));
        let strip = self.project.channels[c].strip;
        let held = self.rack.picks.route.is_some_and(|x| x.0 == c);
        let look = if held { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
        let (d, ink) = kit::face(p, s, r, look, t);
        line.clear();
        let _ = write!(line, "{strip}");
        let number = if strip == 0 { "M" } else { line.as_str() };
        kit::centred(p, Rect::new(d.x, d.y + 1.0, d.w, 18.0), Style { colour: ink, ..kit::LABEL }, number);
        if let Some(st) = self.project.strips.get(strip) {
            kit::centred(p, Rect::new(d.x, d.y + 18.0, d.w, 14.0), kit::CAPTION, &st.name);
        }
        hit(s, kit::touch(r), t);
    }
}

/// `n` of something, in words.
fn many(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::super::rack::tests::{DESK, PHONE, drag, mid, rk, state, tap};
    use super::super::tests::paint_at;
    use super::*;

    const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, meta: false };
    const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false, meta: false };

    /// Channel `c`'s name clicked with the keys `m` held.
    fn click(s: &mut State, c: usize, m: Mods) {
        paint_at(s, DESK.0, DESK.1);
        s.wheel_mods = m;
        let at = mid(s, Cr::Channel(c));
        drag(s, at, &[]);
        s.wheel_mods = Mods::default();
        paint_at(s, DESK.0, DESK.1);
    }

    fn names(s: &State) -> Vec<&str> {
        s.create.project.channels.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn channels_are_chosen_with_ctrl_shift_or_the_switch_and_a_plain_tap_leaves_one() {
        let mut s = state(DESK);
        click(&mut s, 0, Mods::default());
        assert_eq!(s.create.chosen_channels(), [0]);
        click(&mut s, 2, CTRL);
        assert_eq!((s.create.chosen_channels(), s.create.channel), (vec![0, 2], 2));
        click(&mut s, 2, CTRL);
        assert_eq!((s.create.chosen_channels(), s.create.channel), (vec![0], 0), "again, it is left out");
        click(&mut s, 0, CTRL);
        assert_eq!(s.create.chosen_channels(), [0], "the last one stays");
        click(&mut s, 3, SHIFT);
        assert_eq!((s.create.chosen_channels(), s.create.channel), (vec![0, 1, 2, 3], 0));
        click(&mut s, 1, Mods::default());
        assert_eq!(s.create.chosen_channels(), [1]);
        s.create_key(Key::Char('a'), CTRL);
        assert_eq!(s.create.chosen_channels().len(), 5);
        s.create_key(Key::Up, Mods::default());
        s.create_key(Key::Down, Mods::default());
        assert_eq!(s.create.chosen_channels(), [1], "walked by the arrows, only the open one");
        s.create_key(Key::Char('a'), CTRL);
        s.create_key(Key::Escape, Mods::default());
        assert_eq!(s.create.chosen_channels(), [1]);
        // On a phone there are no keys: a switch does it.
        let mut s = state(PHONE);
        super::super::tests::tap(&mut s, Cr::Rack(Rk::Many));
        s.create.bars.more = false;
        s.create.bars.more_at = None;
        for c in [0, 1] {
            tap(&mut s, PHONE, Cr::Channel(c));
        }
        assert_eq!(s.create.chosen_channels(), [0, 1, 4]);
    }

    #[test]
    fn what_is_done_to_one_of_the_chosen_is_done_to_all_and_undone_at_once() {
        let mut s = state(DESK);
        click(&mut s, 0, Mods::default());
        click(&mut s, 2, SHIFT);
        s.create.rack_open(Page::Channel);
        rk(&mut s, Rk::Colour(4));
        rk(&mut s, Rk::Strip(3));
        tap(&mut s, DESK, Cr::Rename(Named::Group(0)));
        s.type_text("Kit");
        s.key(Key::Enter, Mods::default());
        let of = |s: &State| {
            let all = s.create.project.channels.iter();
            all.map(|c| (c.colour, c.strip, c.group.clone())).collect::<Vec<_>>()
        };
        let all = of(&s);
        assert!(all[..3].iter().all(|x| *x == (4, 3, "Kit".into())), "{all:?}");
        assert!(all[3..].iter().all(|x| x.0 == 0 && x.2.is_empty()), "{all:?}");
        rk(&mut s, Rk::EachColour);
        let own = of(&s);
        assert!(own[0].0 != own[1].0 && own[1].0 != own[2].0 && own[..3].iter().all(|x| x.0 > 0), "{own:?}");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(of(&s), all, "one step back for them all");
        s.create_key(Key::Char('m'), Mods::default());
        assert_eq!(s.create.project.channels.iter().filter(|c| c.mute).count(), 3);
        s.create_key(Key::Char('s'), Mods::default());
        assert_eq!(s.create.project.channels.iter().filter(|c| c.solo).count(), 3);
    }

    #[test]
    fn a_knob_turned_takes_the_others_chosen_as_far() {
        let mut s = state(DESK);
        s.create.project.channels[1].volume = 0.5;
        click(&mut s, 0, Mods::default());
        click(&mut s, 1, CTRL);
        let t = Cr::Turn(ParamId::new(0, Slot::Source, CHANNEL_VOLUME));
        let at = mid(&s, t);
        let far = s.create.project.channels[3].volume;
        drag(&mut s, at, &[(at.0, at.1 + 30.0), (at.0, at.1 + 60.0)]);
        let v: Vec<f32> = s.create.project.channels.iter().map(|c| c.volume).collect();
        assert!(v[0] < 0.75 && (v[0] - v[1] - 0.3).abs() < 0.02, "{v:?}");
        assert_eq!(v[3], far);
        s.create_reset(t);
        let v: Vec<f32> = s.create.project.channels.iter().map(|c| c.volume).collect();
        assert_eq!((v[0], v[0], v[3]), (v[1], 0.8, far), "back where they start, both");
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create_wheel(at.0, at.1, -1.0));
        let v: Vec<f32> = s.create.project.channels.iter().map(|c| c.volume).collect();
        assert!(v[0] < 0.8 && (v[0] - v[1]).abs() < 1e-5 && v[3] == far, "by the wheel too: {v:?}");
    }

    #[test]
    fn the_list_of_what_is_shown_is_dragged_along_by_its_rows() {
        let mut s = state(PHONE);
        for (c, name) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
            s.create.project.channels[c].group = name.into();
        }
        s.create.rack_open(Page::Show);
        paint_at(&mut s, PHONE.0, PHONE.1);
        let at = mid(&s, Cr::Rack(Rk::Show(2)));
        drag(&mut s, at, &[(at.0, at.1 - 60.0)]);
        paint_at(&mut s, PHONE.0, PHONE.1);
        assert!(mid(&s, Cr::Rack(Rk::Show(3))).1 < at.1, "the next one stands higher than this one did");
    }

    #[test]
    fn a_route_is_dragged_to_another_strip_tapped_open_and_shown_in_the_mixer() {
        let mut s = state(DESK);
        let at = mid(&s, Cr::Route(0));
        drag(&mut s, at, &[(at.0, at.1 - 2.0 * PER_STRIP)]);
        assert_eq!(s.create.project.channels[0].strip, 3);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.channels[0].strip, 1);
        paint_at(&mut s, DESK.0, DESK.1);
        drag(&mut s, at, &[(at.0, at.1 + 400.0)]);
        assert_eq!(s.create.project.channels[0].strip, 0, "no further than the master");
        paint_at(&mut s, DESK.0, DESK.1);
        let at = mid(&s, Cr::Route(4));
        drag(&mut s, at, &[]);
        assert_eq!((s.create.channel, s.create.project.channels[4].strip), (4, 2), "a tap only opens the strips");
        s.context(at.0, at.1);
        assert_eq!((s.create.section, s.create.desk.strip), (MIXER, 2));
    }

    #[test]
    fn the_chosen_go_to_strips_of_their_own_or_in_a_row_and_name_them() {
        let mut s = state(DESK);
        click(&mut s, 0, Mods::default());
        click(&mut s, 2, SHIFT);
        s.create_key(Key::Char('l'), Mods { shift: true, ..CTRL });
        let strips = |s: &State| s.create.project.channels.iter().map(|c| c.strip).collect::<Vec<_>>();
        assert_eq!(strips(&s), [1, 2, 3, 1, 2], "from the first one's strip on");
        s.create.project.channels[1].colour = 5;
        s.create_key(Key::Char('l'), CTRL);
        assert_eq!(strips(&s), [4, 5, 6, 1, 2]);
        let st = &s.create.project.strips[5];
        assert_eq!((st.name.as_str(), st.colour), ("Snare", 5));
        s.create.rack_open(Page::Channel);
        s.create.project.channels[0].name = "Boom".into();
        rk(&mut s, Rk::NameStrip);
        assert_eq!(s.create.project.strips[4].name, "Boom");
        assert_eq!(s.create.project.strips[0].name, "Master");
    }

    #[test]
    fn the_chosen_are_cloned_moved_and_removed_together() {
        let mut s = state(DESK);
        click(&mut s, 0, Mods::default());
        click(&mut s, 1, CTRL);
        s.create_key(Key::Down, Mods { alt: true, ..Mods::default() });
        assert_eq!(names(&s), ["Hat", "Kick", "Snare", "Clap", "Bass"]);
        assert_eq!(s.create.chosen_channels(), [1, 2], "still those chosen");
        paint_at(&mut s, DESK.0, DESK.1);
        s.create_key(Key::Char('d'), CTRL);
        assert_eq!(names(&s), ["Hat", "Kick", "Kick copy", "Snare", "Snare copy", "Clap", "Bass"]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.chosen_channels(), [2, 4], "the copies are chosen");
        s.create_key(Key::Delete, CTRL);
        assert_eq!(names(&s), ["Hat", "Kick", "Snare", "Clap", "Bass"]);
        s.create_key(Key::Char('a'), CTRL);
        s.create_key(Key::Delete, CTRL);
        assert_eq!(s.create.project.channels.len(), 1, "one always stays");
    }

    #[test]
    fn the_rack_shows_a_kind_or_a_group_and_a_group_is_muted_named_and_ended() {
        let mut s = state(DESK);
        for c in [0, 1] {
            s.create.project.channels[c].group = "Low".into();
        }
        s.create.rack_open(Page::Show);
        let at = |s: &State, show: &Show| s.create.kinds_shown().iter().position(|x| x.0 == *show).unwrap() as u8;
        let n = at(&s, &Show::Drums);
        rk(&mut s, Rk::Show(n));
        assert_eq!((s.create.rack.shown.clone(), s.create.channel), (vec![0, 1, 2, 3], 0), "the bass is no drum");
        let n = at(&s, &Show::Playing);
        rk(&mut s, Rk::Show(n));
        assert_eq!(s.create.rack.shown, [0, 1, 2]);
        let n = at(&s, &Show::Loose);
        rk(&mut s, Rk::Show(n));
        assert_eq!(s.create.rack.shown, [2, 3, 4]);
        let n = at(&s, &Show::Group("Low".into()));
        rk(&mut s, Rk::Show(n));
        assert_eq!(s.create.rack.shown, [0, 1]);
        rk(&mut s, Rk::GroupMute(0));
        assert!(s.create.project.channels[..2].iter().all(|c| c.mute) && !s.create.project.channels[2].mute);
        rk(&mut s, Rk::GroupMute(0));
        assert!(!s.create.project.channels[0].mute);
        tap(&mut s, DESK, Cr::Rename(Named::Crowd(0)));
        s.type_text("Deep");
        s.key(Key::Enter, Mods::default());
        assert_eq!(s.create.rack.picks.show, Show::Group("Deep".into()), "shown on by its new name");
        rk(&mut s, Rk::GroupGone(0));
        assert!(s.create.project.channels.iter().all(|c| c.group.is_empty()));
        assert_eq!((s.create.rack.picks.show.clone(), s.create.rack.shown.len()), (Show::All, 5));
    }

    #[test]
    fn a_channel_taken_away_under_a_finger_is_let_go_of() {
        let mut s = state(DESK);
        s.create.channel = 0;
        for t in [Cr::Route(4), Cr::Mute(4), Cr::Channel(4), Cr::Step(4, 3)] {
            paint_at(&mut s, DESK.0, DESK.1);
            let at = mid(&s, t);
            s.pointer_down(1, at.0, at.1);
            s.create.channel = 4;
            s.create_key(Key::Delete, CTRL);
            assert_eq!(s.create.project.channels.len(), 4);
            s.create_hold(t, at);
            s.pointer_move(1, at.0, at.1 - 60.0);
            s.pointer_up(1, at.1 - 60.0);
            s.pointer_down(1, at.0, at.1);
            s.pointer_up(1, at.1);
            while s.create.project.channels.len() < 5 {
                s.create_key(Key::Char('z'), CTRL);
            }
        }
    }

    #[test]
    fn a_filter_never_hides_the_open_channel_nor_lets_a_hidden_one_be_removed() {
        let mut s = state(DESK);
        s.create.project.move_channel(4, 3);
        s.create.rack_open(Page::Show);
        let n = s.create.kinds_shown().iter().position(|x| x.0 == Show::Drums).unwrap() as u8;
        rk(&mut s, Rk::Show(n));
        assert_eq!(s.create.rack.shown, [0, 1, 2, 4], "not the bass");
        click(&mut s, 2, Mods::default());
        s.create_key(Key::Delete, CTRL);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.project.channels[s.create.channel].name, "Clap", "the next one shown");
        s.create_key(Key::Delete, CTRL);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((names(&s), s.create.channel), (vec!["Kick", "Snare", "Bass"], 1));
        // One added of another kind is open, so it shows, and all shown can be chosen with it.
        s.create.channel = s.create.project.add_channel("Lead", Sound::Bass808);
        paint_at(&mut s, DESK.0, DESK.1);
        s.create_key(Key::Char('a'), CTRL);
        assert_eq!(s.create.chosen_channels(), [0, 1, 3]);
    }

    #[test]
    fn a_channel_that_stops_playing_keeps_its_row_until_the_filter_is_asked_again() {
        let mut s = state(DESK);
        s.create.rack_open(Page::Show);
        let at = |s: &State| s.create.kinds_shown().iter().position(|x| x.0 == Show::Playing).unwrap() as u8;
        let n = at(&s);
        rk(&mut s, Rk::Show(n));
        s.create.channel = 0;
        paint_at(&mut s, DESK.0, DESK.1);
        s.create.project.patterns[0].steps[0].fill(0);
        s.create.channel = 1;
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.rack.shown, [0, 1, 2], "the kick's row is still over the snare's");
        let n = at(&s);
        rk(&mut s, Rk::Show(n));
        assert_eq!(s.create.rack.shown, [1, 2]);
        // Another pattern at the same place has its own.
        let b = s.create.project.add_pattern();
        s.create.project.patterns[b].steps[3][0] = 90;
        s.create.rack_open(Page::Pattern);
        rk(&mut s, Rk::PatternRemove);
        assert_eq!(s.create.rack.shown, [1, 3], "the clap, and the snare as it is open");
    }
}
