//! Special effects on screen: the FX setup page, the pad row the live panel hosts, the strip beside the decks
//! and the kill pad kept in sight wherever an armed effect could fire. Every press goes to the one engine.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{ACCENT, AMBER, BODY, GREEN, LABEL, Lx, RED, SOFT, TITLE, TOUCH, chip, chips, panel};
use crate::sfx::{COLOURS, Cue, SPEEDS};
use crate::state::{State, Target};
use djsugar_light::special::{Kind, Role};

/// What a press on an effects control touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sx {
    /// A device of the kind, by its place in `Kind::ALL`.
    Add(u8),
    Pick(u8),
    Remove,
    Arm(u8),
    Auto(u8),
    Universe(i8),
    Address(i16),
    /// A role of the map, by its place in `Role::ALL`, stepped.
    Role(u8, i8),
    Save,
    /// A pad of the kind: fired on the press, flames and strobes held.
    Pad(u8),
    Blackout,
    Kill,
    Reset,
    Colour(u8),
    Speed(u8),
}

/// The strip's height beside the decks.
pub const STRIP: f32 = 52.0;
const FLAME: u32 = rgb(0xff7a1a);

fn kind_of(n: u8) -> Kind {
    Kind::ALL[usize::from(n) % Kind::ALL.len()]
}

fn slot(k: Kind) -> u8 {
    Kind::ALL.iter().position(|&x| x == k).unwrap_or(0) as u8
}

fn colour(k: Kind) -> u32 {
    match k {
        Kind::Laser => rgb(0x3dff8a),
        Kind::Strobe => rgb(0xf4f4ff),
        Kind::Hazer => rgb(0xa8b4c8),
        Kind::Flame => FLAME,
        Kind::Spark => rgb(0xffd23f),
        Kind::Confetti => rgb(0xff6bd5),
    }
}

/// The FX setup page: devices added by kind, each armed by hand and for auto, the picked one's address and
/// channel map, the laser looks, and the kill pad.
pub(super) fn page(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right) = (r.x + 14.0, r.x + r.w - 14.0);
    let bottom = r.y + r.h;
    let mut y = r.y + 14.0;
    p.text(left, y + 14.0, TITLE, "Special effects");
    let kw = 150.0f32.min((right - left) * 0.4);
    kill(p, s, Rect::new(right - kw, y - 4.0, kw, TOUCH));
    y += 30.0;
    let warn =
        "Flame, spark, confetti and lasers can hurt: they fire only once armed, and leaving the app disarms them";
    p.text_in(left, y + 12.0, right - left - kw - 10.0, Style { colour: RED, ..SOFT }, warn);
    y += 26.0;
    let adds: Vec<String> = Kind::ALL.iter().map(|k| format!("+ {}", k.label().to_uppercase())).collect();
    let items: Vec<(&str, bool, u32, Lx)> =
        adds.iter().zip(0..).map(|(a, n)| (a.as_str(), false, ACCENT, Lx::Sfx(Sx::Add(n)))).collect();
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 10.0;
    let wide = r.w > 720.0;
    let col = if wide { (right - left - 20.0) * 0.5 } else { right - left };
    let fx = &s.lights.sfx;
    let now = crate::clock::now();
    if let Some((i, at)) = fx.confirming
        && let Some(d) = fx.engine.devices().get(i)
        && now.saturating_duration_since(at).as_secs() < 5
    {
        let words = format!(
            "{} will fire on drops with no hand on it. Keep everyone clear of it. Tap AUTO again to confirm",
            d.name
        );
        p.text_in(left, y + 12.0, right - left, Style { colour: AMBER, ..LABEL }, &words);
        y += 26.0;
    }
    let rows: Vec<(String, bool, bool, u8)> = fx
        .engine
        .devices()
        .iter()
        .zip(0..)
        .map(|(d, n)| (format!("{}  U{} @{}", d.name, d.universe, d.address), d.armed, d.auto, n))
        .collect();
    if rows.is_empty() {
        p.text_in(left, y + 14.0, col, SOFT, "No effect devices yet: add one by its kind");
    }
    let picked = fx.picked;
    let mut ly = y;
    for (label, armed, auto, n) in rows {
        if ly + TOUCH > bottom {
            break;
        }
        let bw = 96.0f32.min(col * 0.25);
        let nw = col - 2.0 * (bw + 6.0);
        chip(
            p,
            s,
            Rect::new(left, ly, nw, TOUCH),
            &label,
            picked == Some(usize::from(n)),
            ACCENT,
            Lx::Sfx(Sx::Pick(n)),
        );
        let arm = if armed { "ARMED" } else { "ARM" };
        chip(p, s, Rect::new(left + nw + 6.0, ly, bw, TOUCH), arm, armed, RED, Lx::Sfx(Sx::Arm(n)));
        let confirm = s.lights.sfx.confirming.is_some_and(|c| c.0 == usize::from(n));
        let (word, tint) = if confirm { ("CONFIRM", AMBER) } else { ("AUTO", GREEN) };
        let b = Rect::new(left + nw + bw + 12.0, ly, bw, TOUCH);
        chip(p, s, b, word, auto || confirm, tint, Lx::Sfx(Sx::Auto(n)));
        ly += TOUCH + 6.0;
    }
    let (ex, ey) = if wide { (left + col + 20.0, y) } else { (left, ly + 10.0) };
    editor(p, s, Rect::new(ex, ey, col, bottom - ey - 24.0));
    let note = &s.lights.sfx.note;
    if !note.is_empty() {
        p.text_in(left, bottom - 8.0, right - left, SOFT, note);
    }
}

/// The picked device: where it sits, its channel map, saving and removing it; then the laser looks.
fn editor(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let fx = &s.lights.sfx;
    let mut y = r.y;
    if fx.engine.devices().iter().any(|d| d.kind == Kind::Laser) && y + 2.0 * TOUCH + 40.0 < bottom {
        p.text(left, y + 12.0, LABEL, "LASER LOOK");
        y += 20.0;
        let (c, sp) = fx.laser;
        let mut items: Vec<(&str, bool, u32, Lx)> = COLOURS
            .iter()
            .zip(0..)
            .map(|(&(n, _), k)| (n, c == usize::from(k), ACCENT, Lx::Sfx(Sx::Colour(k))))
            .collect();
        items
            .extend(SPEEDS.iter().zip(0..).map(|(&(n, _), k)| (n, sp == usize::from(k), AMBER, Lx::Sfx(Sx::Speed(k)))));
        let (_, last) = chips(p, s, left, y, right, &items);
        y = last + TOUCH + 10.0;
    }
    let fx = &s.lights.sfx;
    let Some(d) = fx.picked.and_then(|i| fx.engine.devices().get(i)).cloned() else { return };
    if y + TOUCH > bottom {
        return;
    }
    let (uni, addr) = (format!("UNIVERSE {}", d.universe), format!("ADDRESS {}", d.address));
    let items = [
        ("-", false, ACCENT, Lx::Sfx(Sx::Universe(-1))),
        (uni.as_str(), false, ACCENT, Lx::Sfx(Sx::Universe(0))),
        ("+", false, ACCENT, Lx::Sfx(Sx::Universe(1))),
        ("-10", false, ACCENT, Lx::Sfx(Sx::Address(-10))),
        ("-1", false, ACCENT, Lx::Sfx(Sx::Address(-1))),
        (addr.as_str(), false, ACCENT, Lx::Sfx(Sx::Address(0))),
        ("+1", false, ACCENT, Lx::Sfx(Sx::Address(1))),
        ("+10", false, ACCENT, Lx::Sfx(Sx::Address(10))),
    ];
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 10.0;
    p.text(left, y + 12.0, LABEL, "CHANNEL MAP");
    y += 20.0;
    let mut roles: Vec<Role> = d.kind.generic().iter().map(|c| c.0).collect();
    roles.extend(d.channels.iter().map(|c| c.0).filter(|r| !d.kind.generic().iter().any(|g| g.0 == *r)));
    for role in roles {
        if y + TOUCH > bottom {
            return;
        }
        let at = d.channels.iter().find(|c| c.0 == role).map(|c| c.1);
        let words = match at {
            Some(o) => format!("{} on channel {}", role.label(), d.address + o),
            None => format!("{} not used", role.label()),
        };
        let n = Role::ALL.iter().position(|&x| x == role).unwrap_or(0) as u8;
        let bw = TOUCH + 8.0;
        p.text_in(left, y + TOUCH * 0.5 + 5.0, r.w - 2.0 * bw - 16.0, BODY, &words);
        chip(p, s, Rect::new(right - 2.0 * bw - 6.0, y, bw, TOUCH), "-", false, ACCENT, Lx::Sfx(Sx::Role(n, -1)));
        chip(p, s, Rect::new(right - bw, y, bw, TOUCH), "+", false, ACCENT, Lx::Sfx(Sx::Role(n, 1)));
        y += TOUCH + 6.0;
    }
    if y + TOUCH <= bottom {
        let dirty = s.lights.sfx.dirty;
        let items = [("SAVE", dirty, GREEN, Lx::Sfx(Sx::Save)), ("REMOVE", false, RED, Lx::Sfx(Sx::Remove))];
        chips(p, s, left, y, right, &items);
    }
}

/// The kill pad, or while every effect is out its reset.
fn kill(p: &mut Painter, s: &mut State, r: Rect) {
    if s.lights.sfx.engine.killed() {
        chip(p, s, r, "RESET FX", false, AMBER, Lx::Sfx(Sx::Reset));
    } else {
        chip(p, s, r, "KILL ALL", true, RED, Lx::Sfx(Sx::Kill));
    }
}

/// A row of pads, one for each kind set up, then the kill pad: for the live panel to host.
pub fn row(p: &mut Painter, s: &mut State, r: Rect) {
    let kinds: Vec<Kind> =
        Kind::ALL.iter().copied().filter(|k| s.lights.sfx.engine.devices().iter().any(|d| d.kind == *k)).collect();
    let items: Vec<(String, Kind)> = kinds.iter().map(|k| (k.label().to_uppercase(), *k)).collect();
    pads(p, s, r, &items, false);
}

/// The compact strip beside the decks: strobe, blackout, smoke, flame held, spark, confetti and kill.
pub fn strip(p: &mut Painter, s: &mut State, r: Rect) {
    let items: Vec<(String, Kind)> = [Kind::Strobe, Kind::Hazer, Kind::Flame, Kind::Spark, Kind::Confetti]
        .iter()
        .map(|&k| (if k == Kind::Flame { "FLAME HOLD".into() } else { k.label().to_uppercase() }, k))
        .collect();
    pads(p, s, r, &items, true);
}

fn pads(p: &mut Painter, s: &mut State, r: Rect, items: &[(String, Kind)], blackout: bool) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, rgb(0x111318));
    let n = items.len() + 1 + usize::from(blackout);
    let gap = 6.0;
    let w = ((r.w - gap * (n as f32 + 1.0)) / n as f32).max(TOUCH);
    let h = (r.h - 2.0).max(TOUCH);
    let state = s.lights.sfx.engine.state(crate::clock::now());
    let mut x = r.x + gap;
    let mut put = |p: &mut Painter, s: &mut State, label: &str, on: bool, c: u32, t: Lx| {
        if x + w <= r.x + r.w + 0.5 {
            chip(p, s, Rect::new(x, r.y + 1.0, w, h), label, on, c, t);
        }
        x += w + gap;
    };
    for (i, (label, k)) in items.iter().enumerate() {
        if blackout && i == 1 {
            let on = s.lights.blackout;
            put(p, s, "BLACKOUT", on, ACCENT, Lx::Sfx(Sx::Blackout));
        }
        let of = state.iter().filter(|d| d.kind == *k);
        let lit = of.clone().any(|d| d.level > 0.0);
        let armed = of.clone().any(|d| d.armed);
        let c = if armed { colour(*k) } else { rgb(0x4a505c) };
        put(p, s, label, lit, c, Lx::Sfx(Sx::Pad(slot(*k))));
    }
    if s.lights.sfx.engine.killed() {
        put(p, s, "RESET FX", false, AMBER, Lx::Sfx(Sx::Reset));
    } else {
        put(p, s, "KILL ALL", true, RED, Lx::Sfx(Sx::Kill));
    }
}

/// The kill pad over any screen that has drawn none while a device is armed.
pub fn kill_float(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let shown = s.rect_of(Target::Light(Lx::Sfx(Sx::Kill))).is_some();
    if shown || !s.lights.sfx.live() || s.lights.sfx.engine.killed() {
        return;
    }
    p.layer();
    let r = Rect::new(w - 128.0, h * 0.5 - 28.0, 120.0, 56.0);
    panel(p, Rect::new(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0), "");
    kill(p, s, r);
}

impl State {
    pub(super) fn sfx_press(&mut self, t: Sx) {
        let now = crate::clock::now();
        let fx = &mut self.lights.sfx;
        match t {
            Sx::Add(n) => {
                self.lights.mark();
                self.lights.sfx.add(kind_of(n));
            }
            Sx::Pick(n) => fx.picked = Some(usize::from(n)),
            Sx::Remove => {
                self.lights.mark();
                self.lights.sfx.remove();
            }
            Sx::Arm(n) => fx.arm(usize::from(n)),
            Sx::Auto(n) => fx.auto(usize::from(n), now),
            Sx::Universe(by) => fx.edit(|d| d.universe = d.universe.saturating_add_signed(i16::from(by))),
            Sx::Address(by) => fx.edit(|d| d.address = d.address.saturating_add_signed(by)),
            Sx::Role(n, by) => fx.shift_role(Role::ALL[usize::from(n) % Role::ALL.len()], i16::from(by)),
            Sx::Save => fx.save(),
            Sx::Pad(n) => {
                let _ = fx.pad(kind_of(n), true, now);
            }
            Sx::Blackout => self.lights.blackout = !self.lights.blackout,
            Sx::Kill => fx.kill(),
            Sx::Reset => fx.reset(),
            Sx::Colour(n) => fx.laser_look(Some(usize::from(n)), None),
            Sx::Speed(n) => fx.laser_look(None, Some(usize::from(n))),
        }
    }

    pub(super) fn sfx_release(&mut self, t: Sx) {
        if let Sx::Pad(n) = t {
            let _ = self.lights.sfx.pad(kind_of(n), false, crate::clock::now());
        }
    }

    /// Each frame before the rig is sent: the app away disarms, and the auto show and Create cue the effects.
    pub(super) fn sfx_tick(&mut self, m: crate::lights::Music) {
        let now = crate::clock::now();
        self.lights.sfx.away(djsugar_engine::background::away());
        let part = m.playing.then_some(m.part);
        let auto = self.lights.mode != crate::lights::Mode::Manual;
        if auto && part.is_some() && part != self.lights.sfx.part {
            let cue = match m.part {
                crate::lights::Part::Drop => Some(Cue::Drop),
                crate::lights::Part::Build => Some(Cue::Build),
                crate::lights::Part::Break => Some(Cue::Break),
                crate::lights::Part::Groove => None,
            };
            if let Some(c) = cue {
                self.lights.sfx.cue(c, now);
            }
        }
        self.lights.sfx.part = part;
        let on = self.create.fx_cues();
        self.lights.sfx.create_cues(&on, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::time::Duration;

    fn rig() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        for n in 0..Kind::ALL.len() as u8 {
            s.light_press(Lx::Sfx(Sx::Add(n)), 0.0, 0.0);
        }
        s
    }

    fn fx_channels(s: &State) -> Vec<u8> {
        let f = &s.lights.frames;
        let mut v = Vec::new();
        for d in s.lights.sfx.engine.devices() {
            for &(_, o) in &d.channels {
                v.push(f.get(&d.universe).map_or(0, |u| u[usize::from(d.address - 1 + o)]));
            }
        }
        v
    }

    #[test]
    fn an_unarmed_device_never_fires_from_any_surface() {
        let mut s = rig();
        for k in [Kind::Laser, Kind::Flame, Kind::Spark, Kind::Confetti] {
            s.light_press(Lx::Sfx(Sx::Pad(slot(k))), 0.0, 0.0);
        }
        let now = crate::clock::now();
        s.lights.sfx.engine.arm(3, false, true);
        for c in [Cue::Drop, Cue::Build, Cue::Break, Cue::Great, Cue::Chorus] {
            s.lights.sfx.cue(c, now);
        }
        s.lights.sfx.create_cues(&[(0, 0, 1.0), (1, 3, 1.0), (2, 4, 1.0), (3, 5, 1.0)], now);
        s.lights.music = crate::lights::Music { playing: true, part: crate::lights::Part::Drop, ..Default::default() };
        s.sfx_tick(s.lights.music);
        s.lights.tick();
        for d in s.lights.sfx.engine.state(now) {
            assert!(!d.kind.dangerous() || d.level == 0.0, "{} fired unarmed", d.name);
        }
        let dangerous: Vec<usize> = (0..6).filter(|&i| Kind::ALL[i].dangerous()).collect();
        for i in dangerous {
            let d = &s.lights.sfx.engine.devices()[i];
            let f = &s.lights.frames[&d.universe];
            assert!(d.channels.iter().all(|&(_, o)| f[usize::from(d.address - 1 + o)] == 0), "{}", d.name);
        }
    }

    #[test]
    fn kill_all_from_the_strip_blanks_every_channel_in_the_next_frame() {
        let mut s = rig();
        for n in 0..6 {
            s.light_press(Lx::Sfx(Sx::Arm(n)), 0.0, 0.0);
            if !Kind::ALL[usize::from(n)].dangerous() {
                s.light_press(Lx::Sfx(Sx::Arm(n)), 0.0, 0.0);
            }
        }
        assert!(s.lights.sfx.engine.devices().iter().all(|d| d.armed));
        for k in Kind::ALL {
            s.light_press(Lx::Sfx(Sx::Pad(slot(k))), 0.0, 0.0);
        }
        s.lights.tick();
        assert!(fx_channels(&s).iter().any(|&v| v > 0), "the pads fired");
        s.light_press(Lx::Sfx(Sx::Kill), 0.0, 0.0);
        s.lights.tick();
        assert!(fx_channels(&s).iter().all(|&v| v == 0), "one frame after the kill every channel is 0");
        s.light_press(Lx::Sfx(Sx::Pad(slot(Kind::Spark))), 0.0, 0.0);
        s.lights.tick();
        assert!(fx_channels(&s).iter().all(|&v| v == 0), "nothing fires until reset");
    }

    #[test]
    fn cooldowns_hold_from_the_strip_and_from_auto_cues() {
        let mut s = rig();
        let spark = slot(Kind::Spark);
        s.light_press(Lx::Sfx(Sx::Arm(spark)), 0.0, 0.0);
        let t = crate::clock::now();
        assert_eq!(s.lights.sfx.pad(Kind::Spark, true, t), Ok(()));
        let mut f = BTreeMap::new();
        s.lights.sfx.tick(t + Duration::from_secs(4), &mut f);
        let later = t + Duration::from_secs(5);
        assert!(s.lights.sfx.pad(Kind::Spark, true, later).is_err(), "the strip waits out the cooldown");
        s.lights.sfx.auto(usize::from(spark), later);
        s.lights.sfx.auto(usize::from(spark), later);
        assert_eq!(s.lights.sfx.cue(Cue::Drop, later), 0, "and so does an auto cue");
        assert_eq!(s.lights.sfx.cue(Cue::Drop, later + Duration::from_secs(6)), 1);
    }

    #[test]
    fn going_away_disarms_and_the_pads_then_refuse() {
        let mut s = rig();
        let flame = slot(Kind::Flame);
        s.light_press(Lx::Sfx(Sx::Arm(flame)), 0.0, 0.0);
        s.light_press(Lx::Sfx(Sx::Pad(flame)), 0.0, 0.0);
        s.lights.tick();
        assert!(fx_channels(&s).iter().any(|&v| v > 0));
        s.lights.sfx.away(true);
        s.lights.tick();
        assert!(s.lights.sfx.engine.devices().iter().filter(|d| d.kind.dangerous()).all(|d| !d.armed));
        assert!(fx_channels(&s).iter().all(|&v| v == 0));
        s.lights.sfx.away(false);
        assert!(s.lights.sfx.pad(Kind::Flame, true, crate::clock::now()).is_err(), "it stays disarmed on return");
    }
}
