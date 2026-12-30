//! The GEAR setup page: build a custom fixture, find and address RDM devices, lay out pixel strips, fix
//! channels on the way out, teach a MIDI controller, and run an ILDA laser. Each is a tab of its own.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{ACCENT, AMBER, BODY, EDGE, GREEN, Lx, RED, SOFT, TOUCH, chips, desk};
use crate::lights::gear::{self, CAPS, CORNERS, CURVES, Change, Gear, KINDS, ORDERS, Via, action_name, actions};
use crate::lights::{Music, Typing};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme;
use djsugar_light::fixture::Function;
use djsugar_light::midimap::{Action, Event, Source};
use djsugar_light::programmer::Attribute;

/// What a press on the gear page touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gx {
    Tab(u8),
    /// The builder: a box, a channel picked, its job stepped, fine, added, dropped, the kind stepped, a copy of
    /// the picked fixture, kept and patched.
    Box(u8),
    Row(u8),
    Job(i8),
    Fine,
    AddChannel,
    DropChannel,
    Kind(i8),
    Copy,
    Save,
    /// RDM: the scan, every device addressed, and one device identified, moved, its personality stepped.
    Scan,
    AutoAddress,
    Identify(u8),
    Address(u8, i16),
    Personality(u8),
    /// Pixels: a strip or a matrix added, one picked, a size stepped (width, height, universe, address,
    /// pixels per universe), the wiring stepped, the brightness cap stepped, taken out.
    Strip,
    Matrix,
    Layout(u8),
    Size(u8, i16),
    Order,
    Corner,
    Snake,
    Vertical,
    Limit,
    DropLayout,
    /// Fixes of the picked fixture: another fixture, a channel's curve, cap, invert or park, pan and tilt swapped.
    Fixture(i8),
    Curve(u8),
    Cap(u8),
    Invert(u8),
    Park(u8),
    Swap,
    /// MIDI: an action learnt or forgotten, the list paged.
    Learn(u8),
    Forget(u8),
    Page(i8),
    /// The laser: DACs listened for, one picked, a file opened, the test circle, armed, audience scan, the
    /// power, point rate and floor stepped.
    Dacs,
    Dac(u8),
    Ilda,
    Circle,
    Arm,
    Audience,
    Power(i8),
    Rate(i8),
    Floor(i8),
}

const TABS: [&str; 6] = ["BUILD", "RDM", "PIXELS", "FIXES", "MIDI", "LASER"];
const PIXEL_COLOURS: [u32; 4] = [rgb(0x1ec8f0), rgb(0xff6bd5), rgb(0xffb020), rgb(0x3ddc84)];

fn t(g: Gx) -> Lx {
    Lx::Gear(g)
}

fn words(f: Function) -> String {
    format!("{f:?}").to_uppercase()
}

fn job_colour(f: Function) -> u32 {
    match f {
        Function::Red => rgb(0xff4d5a),
        Function::Green => rgb(0x3ddc84),
        Function::Blue => rgb(0x4d7cff),
        Function::White => rgb(0xf4f4ff),
        Function::Amber => AMBER,
        Function::Uv => rgb(0x9b5cff),
        Function::Dimmer => rgb(0xd8dce4),
        Function::Pan | Function::Tilt => ACCENT,
        _ => rgb(0x6c7484),
    }
}

/// The progress strip's words over the page.
pub(super) fn progress(g: &Gear) -> String {
    format!(
        "{} custom fixtures, {} RDM devices, {} pixel layouts, {} MIDI controls",
        g.customs.len(),
        g.devices.len(),
        g.pixels.len(),
        g.midi.bindings.len()
    )
}

pub(super) fn page(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x + 14.0, r.x + r.w - 14.0, r.y + r.h);
    let mut y = r.y + 10.0;
    let tab = s.lights.gear.tab;
    let items: Vec<(&str, bool, u32, Lx)> =
        TABS.iter().zip(0..).map(|(n, i)| (*n, i == tab, ACCENT, t(Gx::Tab(i)))).collect();
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    let note = s.lights.gear.note.clone();
    if !note.is_empty() {
        p.text_in(left, y + 12.0, right - left, SOFT, &note);
        y += 22.0;
    }
    let body = Rect::new(left, y, right - left, bottom - y);
    match tab {
        1 => rdm(p, s, body),
        2 => pixels(p, s, body),
        3 => fixes(p, s, body),
        4 => midi(p, s, body),
        5 => laser(p, s, body),
        _ => build(p, s, body),
    }
}

fn boxed(p: &mut Painter, s: &mut State, r: Rect, n: u8, empty: &str) {
    let typing = s.lights.typing == Some(Typing::Gear(n));
    p.outlined(r.x, r.y, r.w, r.h, 10.0, theme::WELL, 1.0, if typing { ACCENT } else { theme::BORDER });
    let text = if typing { s.lights.text.clone() } else { s.lights.gear.field(n).clone() };
    let base = r.y + r.h * 0.5 + 4.0;
    if text.is_empty() && !typing {
        p.text_in(r.x + 12.0, base, r.w - 24.0, SOFT, empty);
    } else {
        let end = p.text_in(r.x + 12.0, base, r.w - 24.0, BODY, &text);
        if typing {
            p.rect(end + 1.0, r.y + 12.0, 1.5, r.h - 24.0, 0.0, ACCENT);
        }
    }
    hit(s, r, Target::Light(t(Gx::Box(n))));
}

fn build(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let mut y = r.y;
    let w = (r.w - 12.0) / 3.0;
    for (n, empty) in ["Maker", "Model", "Mode"].iter().enumerate() {
        boxed(p, s, Rect::new(left + n as f32 * (w + 6.0), y, w, TOUCH), n as u8, empty);
    }
    y += TOUCH + 8.0;
    if matches!(s.lights.typing, Some(Typing::Gear(_))) {
        let items = [("OK", true, ACCENT, Lx::Typed(true)), ("CANCEL", false, ACCENT, Lx::Typed(false))];
        let (_, last) = chips(p, s, left, y, right, &items);
        y = last + TOUCH + 8.0;
    }
    let f = s.lights.gear.form.clone();
    let kind = format!("{:?}", KINDS[f.kind % KINDS.len()]).to_uppercase();
    let job = f.channels.get(f.picked).map_or(String::new(), |c| words(c.0));
    let fine = f.channels.get(f.picked).is_some_and(|c| c.1);
    let items = [
        ("<", false, ACCENT, t(Gx::Kind(-1))),
        (kind.as_str(), false, ACCENT, t(Gx::Kind(1))),
        (">", false, ACCENT, t(Gx::Kind(1))),
        ("+ CHANNEL", false, ACCENT, t(Gx::AddChannel)),
        ("- CHANNEL", false, ACCENT, t(Gx::DropChannel)),
        ("<", false, ACCENT, t(Gx::Job(-1))),
        (job.as_str(), true, ACCENT, t(Gx::Job(1))),
        (">", false, ACCENT, t(Gx::Job(1))),
        ("FINE", fine, ACCENT, t(Gx::Fine)),
        ("COPY PICKED", false, ACCENT, t(Gx::Copy)),
        ("SAVE AND PATCH", true, GREEN, t(Gx::Save)),
    ];
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 10.0;
    // The preview: one cell per channel in its job's colour, then the channels by number.
    let cell = ((r.w - 4.0) / f.channels.len().max(16) as f32).min(28.0);
    for (i, c) in f.channels.iter().enumerate() {
        let x = left + i as f32 * cell;
        let colour = if c.1 { fade(job_colour(c.0), 0x70) } else { job_colour(c.0) };
        p.outlined(x, y, cell - 2.0, 18.0, 4.0, colour, if i == f.picked { 2.0 } else { 0.0 }, ACCENT);
    }
    y += 26.0;
    let footprint = format!("{} channels", f.channels.len());
    let state = match f.definition() {
        Ok(_) => footprint,
        Err(e) => format!("{footprint}: {e}"),
    };
    p.text_in(left, y + 12.0, r.w, SOFT, &state);
    y += 22.0;
    let labels: Vec<String> = f
        .channels
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{} {}{}", i + 1, words(c.0), if c.1 { " FINE" } else { "" }))
        .collect();
    let rows: Vec<(&str, bool, u32, Lx)> =
        labels.iter().enumerate().map(|(i, l)| (l.as_str(), i == f.picked, ACCENT, t(Gx::Row(i as u8)))).collect();
    let per = (((bottom - y) / (TOUCH + 6.0)).floor().max(0.0) as usize) * 4;
    chips(p, s, left, y, right, &rows[..rows.len().min(per)]);
}

fn rdm(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let mut y = r.y;
    let scanning = s.lights.gear.scanning;
    let items = [
        (if scanning { "SCANNING..." } else { "SCAN" }, scanning, ACCENT, t(Gx::Scan)),
        ("AUTO-ADDRESS ALL", false, AMBER, t(Gx::AutoAddress)),
    ];
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    if s.lights.gear.devices.is_empty() {
        let w = "Scans every USB DMX widget and Art-Net node turned on in INTERFACES for RDM fixtures";
        p.text_in(left, y + 12.0, r.w, SOFT, w);
        return;
    }
    for i in 0..s.lights.gear.devices.len().min(64) {
        if y + TOUCH > bottom {
            return;
        }
        let d = s.lights.gear.devices[i].clone();
        let via = match &d.via {
            Via::Usb(p) => p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()),
            Via::Node(ip, a) => format!("{ip} port {a}"),
        };
        let model = if d.model.is_empty() { format!("{:012X}", d.uid) } else { d.model.clone() };
        let line = match d.info {
            Some(info) => format!(
                "{model}  {via}  address {}  {} channels  personality {} of {}",
                info.address, info.footprint, info.personality, info.personalities
            ),
            None => format!("{model}  {via}  no device info"),
        };
        let n = i as u8;
        let items = [
            ("IDENTIFY", d.identify, AMBER, t(Gx::Identify(n))),
            ("-", false, ACCENT, t(Gx::Address(n, -1))),
            ("+", false, ACCENT, t(Gx::Address(n, 1))),
            ("PERSONALITY", false, ACCENT, t(Gx::Personality(n))),
        ];
        let bw: f32 = items.iter().map(|i| super::chip_width(p, i.0) + 6.0).sum();
        p.text_in(left, y + TOUCH * 0.5 + 5.0, r.w - bw - 8.0, BODY, &line);
        chips(p, s, right - bw, y, right, &items);
        y += TOUCH + 6.0;
    }
}

fn pixels(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let mut y = r.y;
    let g = &s.lights.gear;
    let names: Vec<String> =
        g.pixels.iter().enumerate().map(|(i, l)| format!("{} {}x{}", i + 1, l.width, l.height)).collect();
    let picked = g.pixel;
    let mut items: Vec<(&str, bool, u32, Lx)> =
        vec![("+ STRIP", false, ACCENT, t(Gx::Strip)), ("+ MATRIX", false, ACCENT, t(Gx::Matrix))];
    items.extend(names.iter().enumerate().map(|(i, n)| (n.as_str(), i == picked, ACCENT, t(Gx::Layout(i as u8)))));
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    let Some(l) = s.lights.gear.pixels.get(picked).cloned() else {
        p.text_in(left, y + 12.0, r.w, SOFT, "Add a strip or a matrix wired to a pixel controller");
        return;
    };
    let sizes = [
        format!("WIDE {}", l.width),
        format!("HIGH {}", l.height),
        format!("UNIVERSE {}", l.universe),
        format!("ADDRESS {}", l.address),
        format!("PER UNIVERSE {}", if l.per_universe == 0 { "FULL".into() } else { l.per_universe.to_string() }),
    ];
    let mut items: Vec<(&str, bool, u32, Lx)> = Vec::new();
    for (k, w) in sizes.iter().enumerate() {
        items.push(("-", false, ACCENT, t(Gx::Size(k as u8, -1))));
        items.push((w.as_str(), false, ACCENT, t(Gx::Size(k as u8, 1))));
    }
    let (order, corner) = (format!("{:?}", l.order).to_uppercase(), format!("FROM {:?}", l.start).to_uppercase());
    let limit = format!("BRIGHTEST {:.0}%", l.limit * 100.0);
    items.extend([
        (order.as_str(), false, ACCENT, t(Gx::Order)),
        (corner.as_str(), false, ACCENT, t(Gx::Corner)),
        ("SNAKE", l.snake, ACCENT, t(Gx::Snake)),
        ("BY COLUMN", l.vertical, ACCENT, t(Gx::Vertical)),
        (limit.as_str(), false, ACCENT, t(Gx::Limit)),
        ("REMOVE", false, RED, t(Gx::DropLayout)),
    ]);
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    let clash = djsugar_light::pixel::overlaps(&s.lights.gear.pixels).iter().any(|&(a, b)| a == picked || b == picked);
    let info = format!(
        "{} pixels over {} universe{}{}",
        l.pixels(),
        l.universes(),
        if l.universes() == 1 { "" } else { "s" },
        if clash { ", over another layout's channels" } else { "" }
    );
    p.text_in(left, y + 12.0, r.w, if clash { Style { colour: RED, ..SOFT } } else { SOFT }, &info);
    y += 22.0;
    // The wiring drawn: each pixel in its universe's colour, a line along the order it is fed.
    let area = Rect::new(left, y, r.w, bottom - y - 4.0);
    if area.h < 24.0 {
        return;
    }
    let c = (area.w / l.width as f32).min(area.h / l.height as f32).min(28.0);
    let at = |n: usize| {
        let (x, y) = l.cell(n);
        (area.x + (x as f32 + 0.5) * c, area.y + (y as f32 + 0.5) * c)
    };
    for n in 0..l.pixels().min(4096) {
        let (u, _) = l.slot(n);
        let (x, y) = at(n);
        let colour = PIXEL_COLOURS[usize::from(u.wrapping_sub(l.universe)) % PIXEL_COLOURS.len()];
        if n > 0 {
            p.line(at(n - 1), (x, y), 1.0, fade(EDGE, 0xc0));
        }
        p.disc(x, y, (c * 0.3).max(1.5), colour, fade(colour, if n == 0 { 0xff } else { 0x80 }));
    }
}

fn fixes(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let mut y = r.y;
    let Some(i) = s.lights.picked.filter(|&i| i < s.lights.patch.fixtures.len()) else {
        let items = [("PICK THE FIRST FIXTURE", false, ACCENT, t(Gx::Fixture(1)))];
        chips(p, s, left, y, right, &items);
        return;
    };
    let f = s.lights.patch.fixtures[i].clone();
    let swapped = s.lights.gear.swapped(&f);
    let has = |j: Function| f.mode().find(j).is_some();
    let name = format!("{}  U{} @{}", f.name, f.universe, f.address);
    let mut items = vec![
        ("<", false, ACCENT, t(Gx::Fixture(-1))),
        (name.as_str(), true, ACCENT, t(Gx::Fixture(1))),
        (">", false, ACCENT, t(Gx::Fixture(1))),
    ];
    if has(Function::Pan) && has(Function::Tilt) {
        items.push(("SWAP PAN AND TILT", swapped, AMBER, t(Gx::Swap)));
    }
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    let slots = Gear::slots(&f);
    for (k, c) in f.mode().channels.iter().enumerate().take(64) {
        if y + TOUCH > bottom {
            return;
        }
        let (u, at) = slots[k];
        let fix = s.lights.gear.fixes.slots.get(&(u, at)).copied().unwrap_or_default();
        let curve = format!("{:?}", fix.curve).to_uppercase();
        let cap = fix.cap.map_or("NO CAP".into(), |c| format!("CAP {:.0}%", f32::from(c) / 2.55));
        let park = fix.park.map_or("PARK".into(), |v| format!("PARKED {v}"));
        let n = k as u8;
        let items = [
            (curve.as_str(), fix.curve != Default::default(), ACCENT, t(Gx::Curve(n))),
            (cap.as_str(), fix.cap.is_some(), ACCENT, t(Gx::Cap(n))),
            ("INVERT", fix.invert, ACCENT, t(Gx::Invert(n))),
            (park.as_str(), fix.park.is_some(), AMBER, t(Gx::Park(n))),
        ];
        let bw: f32 = items.iter().map(|i| super::chip_width(p, i.0) + 6.0).sum();
        let words = format!("{}  {}", at + 1, c.name);
        p.text_in(left, y + TOUCH * 0.5 + 5.0, r.w - bw - 8.0, BODY, &words);
        chips(p, s, right - bw, y, right, &items);
        y += TOUCH + 6.0;
    }
}

fn source(b: Option<&Source>) -> String {
    match b {
        Some(Source::Note { channel, note }) => format!("note {note}, channel {}", channel + 1),
        Some(Source::Control { channel, controller }) => format!("control {controller}, channel {}", channel + 1),
        Some(Source::Bend { channel }) => format!("pitch bend, channel {}", channel + 1),
        None => "not learnt".into(),
    }
}

fn midi(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let mut y = r.y;
    let all = actions();
    let port = s.lights.gear.port.clone().unwrap_or_else(|| "no controller heard yet".into());
    p.text_in(left, y + 12.0, r.w, SOFT, &format!("Tap LEARN, then move a pad, knob or fader: {port}"));
    y += 22.0;
    let per = (((bottom - y - TOUCH - 6.0) / (TOUCH + 6.0)).floor().max(1.0)) as usize;
    let first = s.lights.gear.first.min(all.len().saturating_sub(per));
    s.lights.gear.first = first;
    for (k, a) in all.iter().enumerate().skip(first).take(per) {
        let g = &s.lights.gear;
        let learning = g.midi.learning() == Some(a);
        let bound = g.midi.bindings.iter().find(|b| &b.action == a).map(|b| b.source);
        let words = format!(
            "{}  {}",
            action_name(a),
            if learning { "move a control...".into() } else { source(bound.as_ref()) }
        );
        let n = k as u8;
        let items = [("LEARN", learning, AMBER, t(Gx::Learn(n))), ("FORGET", false, ACCENT, t(Gx::Forget(n)))];
        let bw: f32 = items.iter().map(|i| super::chip_width(p, i.0) + 6.0).sum();
        p.text_in(left, y + TOUCH * 0.5 + 5.0, r.w - bw - 8.0, BODY, &words);
        chips(p, s, right - bw, y, right, &items);
        y += TOUCH + 6.0;
    }
    if all.len() > per {
        let items = [("PREVIOUS", false, ACCENT, t(Gx::Page(-1))), ("NEXT", false, ACCENT, t(Gx::Page(1)))];
        chips(p, s, left, y, right, &items);
    }
}

fn laser(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right) = (r.x, r.x + r.w);
    let mut y = r.y;
    let warn = "Lasers can blind. Beams stay above the audience line, dark at each frame's ends and slower than the \
                scanners' limit; arm only with the area clear";
    p.text_in(left, y + 12.0, r.w, Style { colour: RED, ..SOFT }, warn);
    y += 24.0;
    let g = &s.lights.gear;
    let names: Vec<String> = g.dacs.iter().map(|d| format!("{}", d.ip)).collect();
    let picked = g.dac;
    let mut items: Vec<(&str, bool, u32, Lx)> = vec![("FIND DACS", false, ACCENT, t(Gx::Dacs))];
    items.extend(names.iter().enumerate().map(|(i, n)| (n.as_str(), i == picked, ACCENT, t(Gx::Dac(i as u8)))));
    items.push(("OPEN ILDA FILE", false, ACCENT, t(Gx::Ilda)));
    items.push(("TEST CIRCLE", false, ACCENT, t(Gx::Circle)));
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    let g = &s.lights.gear;
    let (armed, confirming, sf) = (g.armed(), g.confirming, g.safety);
    let arm = if armed {
        "DISARM"
    } else if confirming {
        "TAP AGAIN TO ARM"
    } else {
        "ARM"
    };
    let (power, rate) = (format!("POWER {:.0}%", sf.power * 100.0), format!("{} K POINTS/S", sf.rate / 1000));
    let floor = format!("FLOOR {:.0}%", f32::from(sf.floor) / 327.67);
    let items = [
        (arm, armed || confirming, RED, t(Gx::Arm)),
        ("AUDIENCE SCAN", sf.audience, RED, t(Gx::Audience)),
        ("-", false, ACCENT, t(Gx::Power(-1))),
        (power.as_str(), false, ACCENT, t(Gx::Power(1))),
        ("-", false, ACCENT, t(Gx::Rate(-1))),
        (rate.as_str(), false, ACCENT, t(Gx::Rate(1))),
        ("-", false, ACCENT, t(Gx::Floor(-1))),
        (floor.as_str(), false, ACCENT, t(Gx::Floor(1))),
    ];
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    let frames = s.lights.gear.show.len();
    p.text_in(
        left,
        y + 12.0,
        r.w,
        SOFT,
        &format!("{frames} frame{} ready, one a beat", if frames == 1 { "" } else { "s" }),
    );
}

impl State {
    pub(super) fn gear_press(&mut self, x: Gx) {
        let picked = self.lights.picked;
        let l = &mut self.lights;
        let g = &mut l.gear;
        match x {
            Gx::Tab(n) => (g.tab, g.confirming) = (n, false),
            Gx::Box(n) => l.begin_typing(Typing::Gear(n)),
            Gx::Row(n) => g.form.picked = usize::from(n),
            Gx::Job(by) => g.step_job(by),
            Gx::Fine => {
                if let Some(c) = g.form.channels.get_mut(g.form.picked) {
                    c.1 = !c.1;
                }
            }
            Gx::AddChannel => g.add_channel(),
            Gx::DropChannel => g.drop_channel(),
            Gx::Kind(by) => g.form.kind = (g.form.kind as i32 + i32::from(by)).rem_euclid(KINDS.len() as i32) as usize,
            Gx::Copy => match picked.and_then(|i| l.patch.fixtures.get(i)) {
                Some(f) => g.form = gear::Form::of(&f.definition),
                None => g.note = "Pick a fixture to copy first".into(),
            },
            Gx::Save => match g.keep_form() {
                Ok(d) => {
                    g.note = format!("Kept {} {}", d.manufacturer, d.name);
                    l.mark();
                    let (at, group) = (l.next_spot(), l.only.map_or(0, usize::from));
                    l.picked = Some(l.add(d, 0, at, group));
                }
                Err(e) => g.note = e,
            },
            Gx::Scan => {
                let nodes = l.nodes.iter().flat_map(|n| n.outputs.iter().map(|&a| (n.ip, a))).collect();
                g.scan(djsugar_light::usb::ports(), nodes);
            }
            Gx::AutoAddress => g.auto_address(),
            Gx::Identify(i) => {
                let on = !g.devices.get(usize::from(i)).is_some_and(|d| d.identify);
                g.change(usize::from(i), Change::Identify(on));
            }
            Gx::Address(i, by) => {
                if let Some(info) = g.devices.get(usize::from(i)).and_then(|d| d.info) {
                    let a = (i32::from(info.address) + i32::from(by)).clamp(1, 512) as u16;
                    g.change(usize::from(i), Change::Address(a));
                }
            }
            Gx::Personality(i) => {
                if let Some(info) = g.devices.get(usize::from(i)).and_then(|d| d.info) {
                    let next = info.personality % info.personalities.max(1) + 1;
                    g.change(usize::from(i), Change::Personality(next));
                }
            }
            Gx::Strip | Gx::Matrix => {
                let next = l.patch.fixtures.iter().map(|f| f.universe + 1).max().unwrap_or(0);
                let after = g.pixels.iter().map(|p| p.universe + p.universes() as u16).max().unwrap_or(0);
                g.add_layout(x == Gx::Matrix, next.max(after));
                g.save();
            }
            Gx::Layout(n) => g.pixel = usize::from(n),
            Gx::DropLayout => {
                if g.pixel < g.pixels.len() {
                    g.pixels.remove(g.pixel);
                    g.pixel = g.pixel.saturating_sub(1);
                    g.save();
                }
            }
            Gx::Size(..) | Gx::Order | Gx::Corner | Gx::Snake | Gx::Vertical | Gx::Limit => {
                if let Some(p) = g.pixels.get_mut(g.pixel) {
                    reshape(p, x);
                    g.save();
                }
            }
            Gx::Fixture(by) => {
                let n = l.patch.fixtures.len() as i32;
                if n > 0 {
                    let at = picked.map_or(if by > 0 { -1 } else { 0 }, |i| i as i32);
                    l.picked = Some((at + i32::from(by)).rem_euclid(n) as usize);
                }
            }
            Gx::Swap => {
                if let Some(f) = picked.and_then(|i| l.patch.fixtures.get(i)) {
                    g.swap_pan_tilt(f);
                    g.save();
                }
            }
            Gx::Curve(k) | Gx::Cap(k) | Gx::Invert(k) | Gx::Park(k) => {
                let Some(f) = picked.and_then(|i| l.patch.fixtures.get(i)) else { return };
                let Some(&(u, at)) = Gear::slots(f).get(usize::from(k)) else { return };
                let now = l.frames.get(&u).map_or(0, |fr| fr[usize::from(at)]);
                let slot = g.fixes.slot_mut(u, at);
                match x {
                    Gx::Curve(_) => slot.curve = next(&CURVES, slot.curve),
                    Gx::Cap(_) => slot.cap = next(&CAPS, slot.cap),
                    Gx::Invert(_) => slot.invert = !slot.invert,
                    _ => slot.park = if slot.park.is_some() { None } else { Some(now) },
                }
                g.save();
            }
            Gx::Learn(n) => {
                if let Some(a) = actions().get(usize::from(n)) {
                    g.midi.learn(a.clone());
                    g.note = format!("Move the control for {}", action_name(a));
                }
            }
            Gx::Forget(n) => {
                if let Some(a) = actions().get(usize::from(n)) {
                    g.midi.bindings.retain(|b| &b.action != a);
                    g.save();
                }
            }
            Gx::Page(by) => g.first = (g.first as i32 + i32::from(by) * 4).max(0) as usize,
            Gx::Dacs => g.find_dacs(),
            Gx::Dac(n) => g.dac = usize::from(n),
            Gx::Ilda => g.load_ilda(),
            Gx::Circle => g.show = vec![gear::circle()],
            Gx::Arm if g.armed() => g.disarm(),
            Gx::Arm if g.confirming => {
                g.confirming = false;
                g.arm();
            }
            Gx::Arm => g.confirming = true,
            Gx::Audience => {
                g.safety.audience = !g.safety.audience;
                g.disarm();
                g.note = "Audience scanning changed: arm again".into();
            }
            Gx::Power(by) => g.safety.power = (g.safety.power + f32::from(by) * 0.1).clamp(0.1, 1.0),
            Gx::Rate(by) => g.safety.rate = (g.safety.rate as i32 + i32::from(by) * 5_000).clamp(5_000, 40_000) as u32,
            Gx::Floor(by) => {
                g.safety.floor = (i32::from(g.safety.floor) + i32::from(by) * 3_277).clamp(-32_767, 32_767) as i16
            }
        }
    }

    /// Each frame: the laser follows the show, the MIDI controller is heard and its pads lit.
    pub(super) fn gear_tick(&mut self, m: Music) {
        let lit = !self.lights.blackout && self.lights.master > 0.0 && !self.lights.sfx.engine.killed();
        if self.lights.sfx.engine.killed() {
            self.lights.gear.disarm();
        }
        self.lights.gear.tick(m.beat, lit);
        let Some(desk) = &self.desk else { return };
        let g = &mut self.lights.gear;
        if self.editor.is_some() {
            (g.watching, g.told_learning) = (false, false);
            return;
        }
        let learning = g.midi.learning().is_some();
        if !g.watching && (learning || !g.midi.bindings.is_empty()) {
            desk.watch(true);
            g.watching = true;
        }
        if learning != g.told_learning {
            desk.set_learning(learning);
            g.told_learning = learning;
        }
        if !g.watching {
            return;
        }
        for (port, bytes) in desk.heard() {
            if let Some(e) = self.lights.gear.heard(&port, &bytes) {
                self.midi_event(e);
            }
        }
        let l = &self.lights;
        let mut on = vec![(Action::Blackout, l.blackout)];
        on.extend((0..4).map(|n| (Action::Toggle(n), l.scene == Some(n))));
        let out = self.lights.gear.feedback(&on);
        if let (Some(desk), Some(port)) = (&self.desk, &self.lights.gear.port) {
            for m in out {
                desk.send(port, &m);
            }
        }
    }

    fn midi_event(&mut self, e: Event) {
        match e {
            Event::Set(Action::Master, v) => self.lights.master = v,
            Event::Set(Action::Fader(n), v) => self.console.fade_to(desk::fader(n), v),
            Event::Set(Action::Level(_), v) => self.console.set(Attribute::Dimmer, v),
            Event::Press(Action::Blackout, down) => self.lights.blackout = down,
            Event::Press(Action::Flash(n), true) => self.console.flash(desk::fader(n)),
            Event::Press(Action::Flash(n), false) => self.console.unflash(desk::fader(n)),
            Event::Press(Action::Toggle(n), true) => self.lights.scene_pad(n),
            Event::Press(Action::Go(_), true) => self.console.go(),
            Event::Press(Action::Back(_), true) => self.console.back(),
            Event::Press(Action::Effect(n), down) => {
                let pad = super::sfx::Sx::Pad(n as u8);
                if down { self.sfx_press(pad) } else { self.sfx_release(pad) }
            }
            _ => {}
        }
    }
}

fn next<T: Copy + PartialEq>(all: &[T], now: T) -> T {
    all[(all.iter().position(|&x| x == now).unwrap_or(0) + 1) % all.len()]
}

fn reshape(l: &mut djsugar_light::pixel::Layout, x: Gx) {
    let step =
        |v: usize, by: i16, lo: usize, hi: usize| (v as i64 + i64::from(by)).clamp(lo as i64, hi as i64) as usize;
    match x {
        Gx::Size(0, by) => l.width = step(l.width, by, 1, 1024),
        Gx::Size(1, by) => l.height = step(l.height, by, 1, 256),
        Gx::Size(2, by) => l.universe = step(usize::from(l.universe), by, 0, 32_767) as u16,
        Gx::Size(3, by) => l.address = step(usize::from(l.address), by * l.order.channels() as i16, 1, 512) as u16,
        Gx::Size(_, by) => l.per_universe = step(l.per_universe, by * 10, 0, 512 / l.order.channels()),
        Gx::Order => l.order = next(&ORDERS, l.order),
        Gx::Corner => l.start = next(&CORNERS, l.start),
        Gx::Snake => l.snake = !l.snake,
        Gx::Vertical => l.vertical = !l.vertical,
        _ => l.limit = if l.limit <= 0.3 { 1.0 } else { l.limit - 0.25 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::gear::JOBS;

    #[test]
    fn reshaping_a_layout_keeps_it_within_a_universe() {
        let mut l = djsugar_light::pixel::Layout::strip(10, djsugar_light::pixel::Order::Rgb, 0, 1);
        reshape(&mut l, Gx::Size(0, -20));
        assert_eq!(l.width, 1);
        reshape(&mut l, Gx::Size(3, 1));
        assert_eq!(l.address, 4);
        reshape(&mut l, Gx::Size(4, 100));
        assert_eq!(l.per_universe, 170);
        reshape(&mut l, Gx::Limit);
        assert!(l.limit < 1.0);
    }

    #[test]
    fn stepping_wraps_round_the_list() {
        assert_eq!(next(&CURVES, djsugar_light::merge::Curve::Switch), djsugar_light::merge::Curve::Linear);
        assert_eq!(next(&JOBS, Function::Other), Function::Dimmer);
    }
}
