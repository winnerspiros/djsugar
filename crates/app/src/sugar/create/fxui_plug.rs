//! Outside plugins in Create (desktop): the shelf of those on this computer, and the panel of one in a slot or on a
//! channel: how it is doing, its own window, and the parameters picked as its knobs here.

use djsugar_studio::fx::PluginRef;
use djsugar_studio::param::{Desc, ParamId, Slot, desc};
use djsugar_studio::plugin::{Editor, Phase};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Fx, Item, Over};
use super::kit::{self, S1, S2, S3};
use super::mixer::{HOT, OVER, SAFE, toggle};
use super::{Cr, Create, SMALL, TOUCH, chip, say};
use crate::create::plugins::{self, Found};
use crate::create::{Insert, Sound, look};
use crate::state::State;

/// The most of a plugin's parameters that are knobs here.
const KNOBS: usize = 16;
const KNOB: Desc = desc("Knob", 0.0, 1.0, 0.5);

/// What a press on the plugins' shelf or a plugin's panel touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pl {
    /// The plugin at this place of [`plugins::list`] put in the open slot, or on the open channel.
    Put(u16),
    /// The instruments listed, in place of the channel's presets.
    Shelf,
    /// Looks for plugins again, those that would not open too.
    Again,
    Window,
    Restart,
    /// The list of its parameters, and one taken as a knob or let go.
    Parameters,
    Take(u32),
    /// Where an instrument's output past the first goes: the list of strips, and one of them.
    Into(u8),
    Strip(u8, usize),
}

/// The plugins of one sort as tiles, then how the looking goes.
pub(super) fn shelf(instrument: bool) -> Vec<(String, Pl)> {
    let all = plugins::list();
    let ours = all.iter().enumerate().filter(|x| x.1.instrument == instrument);
    let mut out: Vec<(String, Pl)> = ours.map(|(n, f)| (f.name.clone(), Pl::Put(n as u16))).collect();
    match (plugins::scanning(), plugins::failed().len()) {
        (Some((done, of)), _) => out.push((format!("Looking {done}/{of}"), Pl::Again)),
        (None, 0) => out.push(("Look again".into(), Pl::Again)),
        (None, n) => out.push((format!("{n} failed: retry"), Pl::Again)),
    }
    out
}

impl Create {
    /// Where the panel's plugin is: the open slot, or in the SOUND section the open channel.
    fn plug_at(&self) -> (usize, Option<u8>) {
        match self.insert.filter(|_| self.section == super::MIXER) {
            Some((i, k)) => (i, Some(k)),
            None => (self.channel, None),
        }
    }

    pub(super) fn plug_press(&mut self, s: &mut State, t: Pl) {
        let at = self.plug_at();
        match t {
            Pl::Put(n) => {
                if let Some(found) = plugins::list().into_iter().nth(usize::from(n)) {
                    self.put_plug(s, found);
                }
            }
            Pl::Shelf => self.show(Over::Instruments),
            Pl::Again if plugins::failed().is_empty() => plugins::scan_again(),
            Pl::Again => {
                for (file, why) in plugins::failed() {
                    crate::log::note(&format!("the plugin {} would not open: {why}", file.display()));
                }
                plugins::retry();
            }
            Pl::Parameters => self.show(Over::Parameters),
            Pl::Take(id) => self.take_parameter(s, id),
            Pl::Into(n) => self.show(Over::Output(n)),
            Pl::Strip(n, to) => {
                self.edit();
                let c = &mut self.project.channels[self.channel];
                let own = c.strip;
                let n = usize::from(n);
                if c.outputs.len() <= n {
                    c.outputs.resize(n + 1, own);
                }
                c.outputs[n] = to;
                self.fx.over = Over::None;
            }
            Pl::Window | Pl::Restart => {
                let Some((all, place)) = self.live.as_ref().and_then(|l| l.plugin(at.0, at.1)) else { return };
                if t == Pl::Restart {
                    all.restart(place);
                } else {
                    all.show_editor(place, all.editor(place) != Editor::Shown);
                }
            }
        }
    }

    /// Puts a plugin where the panel is open, and starts the studio so that it loads.
    fn put_plug(&mut self, s: &mut State, found: Found) {
        self.edit();
        match self.plug_at() {
            (i, Some(k)) => {
                let n = self.project.add_plugin(found.plugin);
                self.project.strips[i].inserts[usize::from(k)] = Insert { plugin: Some(n), ..Insert::new(0) };
            }
            (c, None) => {
                self.project.set_sound(c, Sound::Plugin(found.plugin));
                self.project.channels[c].name = found.name;
            }
        }
        self.fx.over = Over::None;
        self.start(s);
    }

    /// The open slot's plugin as the project has it.
    fn plug_ref(&self, ins: &Insert) -> Option<&PluginRef> {
        self.project.plugins.get(usize::from(ins.plugin?))
    }

    /// Parameter `id` of the open slot's plugin taken as a knob, or let go; the knobs stand where the plugin has them.
    fn take_parameter(&mut self, s: &mut State, id: u32) {
        let Some((i, k)) = self.insert else { return };
        let Some(was) = self.plug_ref(&self.project.strips[i].inserts[usize::from(k)]).cloned() else { return };
        let mut knobs = was.knobs.clone();
        match knobs.iter().position(|x| *x == id) {
            Some(n) => drop(knobs.remove(n)),
            None if knobs.len() < KNOBS => knobs.push(id),
            None => return say(s, format!("{KNOBS} knobs at most: let one go first")),
        }
        self.edit();
        self.set_knobs(i, k, PluginRef { knobs, ..was });
    }

    /// Gives slot `k` of strip `i` the plugin `to`, whose knobs keep the values they have by parameter.
    fn set_knobs(&mut self, i: usize, k: u8, to: PluginRef) {
        let slot = usize::from(k);
        let old = self.plug_ref(&self.project.strips[i].inserts[slot]).map(|p| p.knobs.clone()).unwrap_or_default();
        let ids = to.knobs.clone();
        let n = self.project.add_plugin(to);
        let ins = &mut self.project.strips[i].inserts[slot];
        let was = ins.knobs;
        for (n, id) in ids.iter().enumerate().take(KNOBS) {
            if let Some(o) = old.iter().position(|x| x == id) {
                ins.knobs[n] = was[o];
            }
        }
        ins.plugin = Some(n);
        self.fx.fresh = true;
    }

    /// Each frame the panel shows: a plugin just loaded gets its maker's knobs, and knobs moved in its own window
    /// move here.
    fn plug_tick(&mut self, i: usize, k: u8) {
        let Some((all, place)) = self.live.as_ref().and_then(|l| l.plugin(i, Some(k))) else { return };
        if all.phase(place) != Some(Phase::Running) {
            return;
        }
        let Some(plugin) = self.plug_ref(&self.project.strips[i].inserts[usize::from(k)]).cloned() else { return };
        if plugin.knobs.is_empty() {
            let knobs = all.suggested(place);
            if !knobs.is_empty() {
                self.set_knobs(i, k, PluginRef { knobs, ..plugin });
            }
            return;
        }
        // While a finger turns one here, the plugin follows it.
        if self.grab.is_none() && all.editor(place) == Editor::Shown || self.fx.fresh {
            let now = all.knobs(place);
            self.fx.fresh = now.len() != plugin.knobs.len();
            let ins = &mut self.project.strips[i].inserts[usize::from(k)];
            for (knob, x) in ins.knobs.iter_mut().zip(&now) {
                if (*knob - x.value).abs() > 2e-3 {
                    *knob = x.value;
                }
            }
        }
    }

    /// The row a plugin's panel starts with: its light and mix, how it is doing and its window. The room under it.
    fn plug_head(&self, p: &mut Painter, s: &mut State, r: Rect, ins: Option<&Insert>) -> Rect {
        let at = self.plug_at();
        let mut x = r.x;
        if let Some(ins) = ins {
            toggle(p, s, Rect::new(x, r.y, TOUCH, TOUCH), "On", !ins.off, SAFE, Cr::Fx(Fx::On));
            x += TOUCH + S2;
        }
        let under = Rect::new(r.x, r.y + TOUCH + S2, r.w, r.h - TOUCH - S2);
        let Some((all, place)) = self.live.as_ref().and_then(|l| l.plugin(at.0, at.1)) else {
            p.text(x, r.y + 28.0, SMALL, "Press play to load it");
            return under;
        };
        let (said, ink) = match all.phase(place) {
            Some(Phase::Running) => {
                match all.editor(place) {
                    Editor::Missing => p.text(x, r.y + 28.0, SMALL, "No window of its own") + S2,
                    now => {
                        let b = Rect::new(x, r.y, 116.0, TOUCH);
                        let open = now == Editor::Shown;
                        chip(
                            p,
                            s,
                            b,
                            if open { "Close window" } else { "Open window" },
                            open,
                            Cr::Fx(Fx::Plug(Pl::Window)),
                        );
                        b.w + S2
                    }
                };
                x += 116.0 + S2;
                let load = all.load(place);
                (format!("{:.0}% of a core", load * 100.0), if load > 0.6 { OVER } else { kit::TEXT2 })
            }
            Some(Phase::Stopped(why)) => {
                chip(p, s, Rect::new(x, r.y, 116.0, TOUCH), "Start again", false, Cr::Fx(Fx::Plug(Pl::Restart)));
                x += 116.0 + S2;
                (why, OVER)
            }
            Some(Phase::Starting) => ("Loading...".into(), HOT),
            None => ("Waiting for the studio".into(), HOT),
        };
        if ins.is_some() {
            chip(
                p,
                s,
                Rect::new(x, r.y, 92.0, TOUCH),
                "Knobs...",
                self.fx.over == Over::Parameters,
                Cr::Fx(Fx::Plug(Pl::Parameters)),
            );
            x += 92.0 + S2;
            // A parameter moved in its own window can be taken as a knob here at once.
            let taken = ins.and_then(|i| self.plug_ref(i)).map(|p| p.knobs.as_slice()).unwrap_or_default();
            let moved = self.live.as_ref().and_then(|l| l.plugin_touched());
            if let Some(t) = moved.filter(|t| t.place == place && !taken.contains(&t.id)) {
                let label = format!("Add {}", t.name);
                let w = (p.text_width(kit::LABEL, &label) + S3 * 2.0).clamp(80.0, 180.0);
                chip(p, s, Rect::new(x, r.y, w, TOUCH), &label, false, Cr::Fx(Fx::Plug(Pl::Take(t.id))));
                x += w + S2;
            }
        }
        p.text_in(x, r.y + 28.0, r.x + r.w - x, Style { colour: ink, ..SMALL }, &said);
        under
    }

    pub(super) fn plug_panel(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        (i, k): (usize, u8),
        ins: &Insert,
        tint: u32,
    ) {
        self.plug_tick(i, k);
        let body = self.plug_head(p, s, r, Some(ins));
        let taken = self.plug_ref(ins).map(|p| p.knobs.clone()).unwrap_or_default();
        let live = self.live.as_ref().and_then(|l| l.plugin(i, Some(k)));
        if self.fx.over == Over::Parameters {
            let all = live.map(|(all, at)| all.parameters(at)).unwrap_or_default();
            let rows: Vec<_> =
                all.into_iter().map(|(id, name)| (name, taken.contains(&id), Fx::Plug(Pl::Take(id)), None)).collect();
            return self.list_rows(p, s, body, &rows);
        }
        let known = live.map(|(all, at)| all.knobs(at)).unwrap_or_default();
        let items: Vec<Item> = (0..taken.len().min(KNOBS))
            .map(|n| {
                let v = ins.knobs[n];
                let id = ParamId::new(i as u16, Slot::Insert(k), n as u8);
                let own = known.get(n);
                let name = own.map_or_else(|| format!("Knob {}", n + 1), |k| k.name.clone()).into();
                // In the plugin's own words, where it has any.
                let text = own.filter(|k| !k.text.is_empty()).map(|k| k.text.clone());
                Item { id, name, text: text.unwrap_or_else(|| format!("{:.0}%", v * 100.0)), places: None, v, d: KNOB }
            })
            .collect();
        if items.is_empty() {
            return kit::centred(
                p,
                body,
                SMALL,
                "KNOBS... picks which of its parameters stand here, for automation and learning",
            );
        }
        self.board(p, s, body, &items, tint);
    }

    /// Whether the SOUND section shows an outside instrument, or the shelf of them.
    pub(super) fn plug_shown(&self) -> bool {
        self.fx.over == Over::Instruments || matches!(self.project.channels[self.channel].sound, Sound::Plugin(_))
    }

    /// A button for each of an instrument's outputs past the first, saying which strip it plays into. The room under
    /// them.
    fn plug_outputs(&self, p: &mut Painter, s: &mut State, r: Rect, names: &[String]) -> Rect {
        if names.is_empty() {
            return r;
        }
        let ch = &self.project.channels[self.channel];
        let cols = ((r.w / 180.0).floor() as usize).max(1);
        let w = (r.w - S1 * (cols - 1) as f32) / cols as f32;
        // As many rows as leave the name under them its room.
        let rows = names.len().div_ceil(cols).min(((r.h - 60.0) / (TOUCH + S1)).floor().max(1.0) as usize);
        for (n, name) in names.iter().enumerate().take(rows * cols) {
            let to = ch.outputs.get(n).and_then(|&k| self.project.strips.get(k));
            let to = to.map_or("with the first", |st| st.name.as_str());
            let b = Rect::new(r.x + (n % cols) as f32 * (w + S1), r.y + (n / cols) as f32 * (TOUCH + S1), w, TOUCH);
            chip(p, s, b, &format!("{name}:  {to}"), false, Cr::Fx(Fx::Plug(Pl::Into(n as u8))));
        }
        let used = rows as f32 * (TOUCH + S1);
        Rect::new(r.x, r.y + used, r.w, r.h - used)
    }

    /// The way to the outside instruments, where the computer may have some.
    pub(super) fn plug_chip(&self, p: &mut Painter, s: &mut State, r: Rect) {
        if !plugins::list().is_empty() || plugins::scanning().is_some() {
            chip(p, s, r, "Plugins", self.fx.over == Over::Instruments, Cr::Fx(Fx::Plug(Pl::Shelf)));
        }
    }

    pub(super) fn plug_sound(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let r = Rect::new(r.x + S2, r.y, r.w - S2 * 2.0, r.h - S1);
        if self.fx.over == Over::Instruments {
            let rows: Vec<_> = shelf(true).into_iter().map(|(name, t)| (name, false, Fx::Plug(t), None)).collect();
            return self.list_rows(p, s, r, &rows);
        }
        let body = self.plug_head(p, s, r, None);
        if let Over::Output(n) = self.fx.over {
            let ch = &self.project.channels[self.channel];
            let on = ch.outputs.get(usize::from(n)).copied().unwrap_or(ch.strip);
            let strips = self.project.strips.iter().enumerate();
            let rows: Vec<_> =
                strips.map(|(k, st)| (st.name.clone(), k == on, Fx::Plug(Pl::Strip(n, k)), None)).collect();
            return self.list_rows(p, s, body, &rows);
        }
        let outputs = self.live.as_ref().and_then(|l| l.plugin(self.channel, None)).map(|(all, at)| all.outputs(at));
        let body = self.plug_outputs(p, s, body, &outputs.unwrap_or_default());
        let Sound::Plugin(plugin) = &self.project.channels[self.channel].sound else { return };
        let name = plugin.file.file_stem().map_or(plugin.id.clone(), |f| f.to_string_lossy().into_owned());
        let c = Rect::new(body.x, body.y + S3, body.w, 40.0);
        kit::centred(p, c, Style { colour: look::hue(self.channel), ..kit::NUMBER }, &name);
        let c = Rect::new(body.x, c.y + 40.0, body.w, 20.0);
        kit::centred(p, c, SMALL, "Its sound is set in its own window and kept with the project");
    }
}

#[cfg(test)]
mod tests {
    use djsugar_studio::fx::PluginFormat;

    use super::super::tests::paint_at;
    use super::*;
    use crate::state::{Target, View};

    fn plugin(knobs: &[u32]) -> PluginRef {
        let file = "/plugins/Warm Comp.clap".into();
        PluginRef { format: PluginFormat::Clap, file, id: "maker.warm".into(), state: None, knobs: knobs.to_vec() }
    }

    #[test]
    fn a_plugin_sits_in_a_slot_by_its_name_and_its_picked_knobs_keep_their_values() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        let n = s.create.project.add_plugin(plugin(&[7, 9]));
        let slot = &mut s.create.project.strips[1].inserts[0];
        *slot = Insert { plugin: Some(n), ..Insert::new(0) };
        (slot.knobs[0], slot.knobs[1]) = (0.2, 0.9);
        let ins = *slot;
        assert_eq!(s.create.slot_name(&ins), "Warm Comp");
        s.create.insert = Some((1, 0));
        for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
            paint_at(&mut s, w, h);
            let id = ParamId::new(1, Slot::Insert(0), 1);
            assert!(s.rect_of(Target::Create(Cr::Turn(id))).is_some(), "its second knob is on the board at {w}");
        }
        // The first knob let go: the other takes its place with the value it had; another taken comes last.
        s.with_create(|c, s| c.plug_press(s, Pl::Take(7)));
        s.with_create(|c, s| c.plug_press(s, Pl::Take(3)));
        let ins = s.create.project.strips[1].inserts[0];
        assert_eq!(s.create.plug_ref(&ins).map(|p| p.knobs.clone()), Some(vec![9, 3]));
        assert_eq!(ins.knobs[0], 0.9);
        for id in 100..120 {
            s.with_create(|c, s| c.plug_press(s, Pl::Take(id)));
        }
        let ins = s.create.project.strips[1].inserts[0];
        assert_eq!(s.create.plug_ref(&ins).map(|p| p.knobs.len()), Some(KNOBS), "no more than fit");
    }

    #[test]
    fn a_channel_with_an_outside_instrument_shows_its_window_in_place_of_presets() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Plugin(plugin(&[])));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.knobs_shown());
        let presets =
            s.hits.iter().any(|h| matches!(h.target, Target::Create(Cr::Sound(super::super::sound::Sp::Preset(_)))));
        assert!(!presets);
    }

    #[test]
    fn an_instruments_second_output_is_sent_to_a_strip_by_touch() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Plugin(plugin(&[])));
        s.create.project.channels[c].strip = 1;
        s.with_create(|c, s| c.plug_press(s, Pl::Into(1)));
        for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
            paint_at(&mut s, w, h);
            let t = Target::Create(Cr::Fx(Fx::Plug(Pl::Strip(1, 3))));
            assert!(s.rect_of(t).is_some(), "the strips are listed at {w}");
        }
        s.with_create(|c, s| c.plug_press(s, Pl::Strip(1, 3)));
        assert_eq!(s.create.project.channels[c].outputs, [1, 3], "the one before it stays with the channel");
        assert_eq!(s.create.fx.over, Over::None);
    }
}
