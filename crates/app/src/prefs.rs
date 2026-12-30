//! Settings: a card with the pages down the left and the open page's options
//! on the right, and the app menu that opens it.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::chord::Chord;
use crate::interop::Tap;
use crate::listen::glass::mix;
use crate::listen::motion::{Feel, key};
use crate::settings::{self, Kind, Opt, Row};
use crate::state::{PageMenu, State, Target, View};
use crate::sugar::{fade, hit};
use crate::theme::{self, Line, Mark};

const SIDE: u32 = rgb(0x141416);
const OFF: u32 = rgb(0x3a3a3e);

/// How the settings move: critically damped, settled in about a fifth of a second.
const EASE: Feel = Feel(520.0, 1.0);
/// Seconds a glide to the top of a page takes.
pub const JUMP: f32 = 0.22;
/// How far a page slides as it comes in, in points.
const SLIDE: f32 = 28.0;
const K_CARD: u32 = 1;
const K_PAGE: u32 = 2;
const K_TAB: u32 = 3;
const K_SWITCH: u32 = 4;
const K_PICK: u32 = 5;
const K_MENU: u32 = 6;
const K_DROP: u32 = 7;
/// Points over which a row fades and rises in as it nears an edge of the page with more beyond it.
const REVEAL: f32 = 40.0;
/// How far a row at an edge sits off its place, in points.
const RISE: f32 = 12.0;

/// A page is picked: the card rises in when it was shut, else the new page slides in from the side it lies on.
pub fn turn(s: &mut State, to: usize) {
    match s.prefs {
        None => s.prefs_motion.set(key(K_CARD, 0), 0.0),
        Some(from) if from != to => s.prefs_motion.set(key(K_PAGE, 0), if to > from { 1.0 } else { -1.0 }),
        Some(_) => {}
    }
}

/// The spring `k` on its way to `to` from `from` when new; straight there with reduced motion.
fn ease(s: &mut State, k: u64, from: f32, to: f32, near: f32) -> f32 {
    if s.settings.on(Opt::Calm) {
        return to;
    }
    s.prefs_motion.from(k, from, to, EASE, near)
}
const HOVER: u32 = rgb(0x3a3a3d);

/// The app menu, under its button: File, Edit, View and Help, each a submenu.
pub fn app_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if !s.app_menu {
        return;
    }
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::AppMenu);
    let at = s.rect_of(Target::AppMenu).map_or((8.0, 44.0), |b| (b.x, b.y + b.h + 4.0));
    let lines = [
        Line::sub("File", 0),
        Line::sub("Edit", 3),
        Line::sub("View", 1),
        Line::sub("Help", 2),
        Line::Rule,
        Line::item("Settings", Target::Prefs(0)).hint("Ctrl+,"),
        Line::item("Quit", Target::Quit).hint("Ctrl+Q"),
    ];
    let (open, r) = theme::menu(p, s, at, screen, &lines);
    let Some(top) = open else { return };
    let sub: Vec<Line> = match s.submenu {
        Some(0) => vec![
            Line::item("Record Mix", Target::Record).mark(Mark::Check(s.recorder.is_some())).hint("Ctrl+R"),
            Line::item("Auto Mix", Target::AutoDj).mark(Mark::Check(s.auto.is_some())).hint("Shift+F12"),
            Line::Rule,
            Line::item("Load Selected on Deck A", Target::LoadPick(0)).hint("Ctrl+O"),
            Line::item("Load Selected on Deck B", Target::LoadPick(1)).hint("Ctrl+Shift+O"),
            Line::Rule,
            Line::item("Look for New Tracks", Target::Rescan),
            Line::item("Music Folders", Target::Prefs(5)),
            Line::Rule,
            Line::item("Import from Other Apps…", Target::Interop(Tap::Open(false))),
            Line::item("Export to Other Apps…", Target::Interop(Tap::Open(true))),
            Line::item("Sync to Other Apps", Target::Interop(Tap::Sync)).enabled(crate::interop::can_sync()),
            Line::Rule,
            Line::item("Import Controller Mapping…", Target::MapImport),
            Line::item("Export Controller Mappings…", Target::Prefs(4)),
        ],
        Some(3) => vec![
            Line::item("Find", Target::Find).hint("Ctrl+F"),
            Line::item("New Playlist", Target::NewPlaylist).hint("Ctrl+N"),
        ],
        Some(1) => {
            let mut v = vec![
                Line::item("Zoom Waveforms In", Target::WaveZoom(1)).hint("Ctrl+="),
                Line::item("Zoom Waveforms Out", Target::WaveZoom(-1)).hint("Ctrl+-"),
                Line::item("Reset Waveform Zoom", Target::WaveZoom(0)).hint("Ctrl+0"),
                Line::Rule,
                Line::item("Taller Waveforms", Target::WaveHeight(1)),
                Line::item("Shorter Waveforms", Target::WaveHeight(-1)),
                Line::item("Reset Waveform Height", Target::WaveHeight(0)),
                Line::Rule,
            ];
            let views = [
                ("Decks", View::Dj),
                ("Waveforms", View::Wave),
                ("Library", View::Lib),
                ("Effects Station", View::Fx),
                ("Streaming", View::Stream),
                ("Controller", View::Ctl),
            ];
            v.extend(views.into_iter().enumerate().map(|(i, (n, view))| {
                Line::item(n, Target::View(view)).mark(Mark::Check(s.view == view)).hint(format!("Ctrl+Alt+{}", i + 1))
            }));
            v.push(Line::Rule);
            v.push(Line::item("Effects Bar", Target::ToggleFx).mark(Mark::Check(s.show_fx)).hint("Ctrl+5"));
            v.push(Line::item("Samplers Bar", Target::ToggleSamplers).mark(Mark::Check(s.show_samplers)));
            // A phone has no window to shrink.
            if !cfg!(target_os = "android") {
                v.push(Line::Rule);
                v.push(Line::item("Mini Player", Target::Mini));
            }
            v
        }
        _ => vec![
            Line::item("User Guide", Target::Open(0)),
            Line::item("Keyboard Shortcuts", Target::Prefs(3)),
            Line::item("Your First Mix", Target::Tour).mark(Mark::Check(s.tour.is_some())),
            Line::Rule,
            Line::item("Report a Problem", Target::Open(1)),
            Line::item("Keep a Log", Target::Pref(Opt::Log)).mark(Mark::Check(s.settings.on(Opt::Log))),
            Line::item(if cfg!(target_os = "android") { "Send the Log" } else { "Show the Log" }, Target::Open(4)),
            Line::item("Show the App's Files", Target::Open(2)),
            Line::Rule,
            Line::item(
                if crate::update::restart_waits() {
                    "About DJ Sugar · Restart to Finish Update"
                } else {
                    "About DJ Sugar"
                },
                Target::Prefs(settings::ABOUT as u8),
            ),
        ],
    };
    theme::submenu(p, s, r, top, screen, &sub);
}

/// The settings card over a dimmed screen.
pub fn overlay(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    s.prefs_motion.begin();
    let Some(page) = s.prefs else { return };
    p.layer();
    let opened = ease(s, key(K_CARD, 0), 1.0, 1.0, 0.001);
    p.rect(0.0, 0.0, w, h, 0.0, fade(rgb(0x000000), (opened * 160.0) as u32));
    hit(s, Rect::new(0.0, 0.0, w, h), Target::PrefsClose);
    let card = p.mark();
    let margin = if w < 700.0 { 8.0 } else { 48.0 };
    let cw = (w - 2.0 * margin).min(1000.0);
    let ch = (h - 2.0 * margin).min(700.0);
    let r = Rect::new((w - cw) * 0.5, (h - ch) * 0.5, cw, ch);
    p.glow(r.x, r.y + 8.0, r.w, r.h, 12.0, 24.0, fade(rgb(0x000000), 0xc0));
    p.outlined(r.x, r.y, r.w, r.h, 12.0, theme::PANEL, 1.0, theme::BORDER);
    hit(s, r, Target::MenuBody);
    // Pages down the left; a narrow screen has no room beside them, and lists them across its top instead.
    let narrow = cw < 560.0;
    let sw = if narrow { 0.0 } else { 220.0 };
    let mut head = 16.0;
    if narrow {
        p.text(r.x + 16.0, r.y + 36.0, Style::new(20.0, Weight::Bold, theme::TEXT), "Settings");
        let (mut x, mut y) = (r.x + 12.0, r.y + 54.0);
        let mut pills = [Rect::new(0.0, 0.0, 0.0, 0.0); settings::PAGES.len()];
        for (n, name) in settings::PAGES.iter().enumerate() {
            let st = Style::new(13.0, if n == page { Weight::Semibold } else { Weight::Regular }, theme::TEXT);
            let bw = p.text_width(st, name) + 22.0;
            if x + bw > r.x + r.w - 12.0 {
                (x, y) = (r.x + 12.0, y + 36.0);
            }
            pills[n] = Rect::new(x, y, bw, 30.0);
            x += bw + 6.0;
        }
        for (n, b) in pills.iter().enumerate() {
            let t = Target::Prefs(n as u8);
            p.rect(b.x, b.y, b.w, b.h, 15.0, if s.pressed(t) { HOVER } else { theme::CONTROL });
        }
        // The lit pill glides to the page picked, across rows too.
        let on = pills[page.min(pills.len() - 1)];
        let mx = ease(s, key(K_TAB, 1), on.x, on.x, 0.3);
        let my = ease(s, key(K_TAB, 2), on.y, on.y, 0.3);
        let mw = ease(s, key(K_TAB, 3), on.w, on.w, 0.3);
        p.rect(mx, my, mw, 30.0, 15.0, theme::ACCENT);
        for (n, (name, b)) in settings::PAGES.iter().zip(pills).enumerate() {
            let st = Style::new(13.0, if n == page { Weight::Semibold } else { Weight::Regular }, theme::TEXT);
            theme::centred(p, b, st, name);
            hit(s, b, Target::Prefs(n as u8));
        }
        head = y + 30.0 - r.y;
        p.rect(r.x, r.y + head + 9.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    } else {
        p.rect(r.x + 1.0, r.y + 1.0, sw, r.h - 2.0, 11.0, SIDE);
        p.rect(r.x + sw, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        p.text(r.x + 14.0, r.y + 38.0, Style::new(20.0, Weight::Bold, theme::TEXT), "Settings");
        // The page's mark glides down the list to the page picked, its words taking the accent as it arrives.
        let at = ease(s, key(K_TAB, 0), page as f32, page as f32, 0.002);
        p.rect(r.x + 8.0, r.y + 60.0 + at * 40.0, sw - 16.0, 36.0, 8.0, HOVER);
        for (n, name) in settings::PAGES.iter().enumerate() {
            let b = Rect::new(r.x + 8.0, r.y + 60.0 + n as f32 * 40.0, sw - 16.0, 36.0);
            let on = n == page;
            let t = Target::Prefs(n as u8);
            if !on && s.lit(t) {
                p.rect(b.x, b.y, b.w, b.h, 8.0, HOVER);
            }
            let near = (1.0 - (at - n as f32).abs()).clamp(0.0, 1.0);
            let st = Style::new(
                14.0,
                if on { Weight::Semibold } else { Weight::Regular },
                mix(theme::TEXT, theme::ACCENT, near),
            );
            p.text_in(b.x + 10.0, b.y + 23.0, b.w - 16.0, st, name);
            hit(s, b, t);
        }
    }
    let close = Rect::new(r.x + r.w - 40.0, r.y + 14.0, 26.0, 26.0);
    let down = s.pressed(Target::PrefsClose);
    p.rect(close.x, close.y, close.w, close.h, 13.0, if down { HOVER } else { theme::CONTROL });
    let (cx, cy) = (close.x + 13.0, close.y + 13.0);
    p.line((cx - 5.0, cy - 5.0), (cx + 5.0, cy + 5.0), 1.6, theme::DIM);
    p.line((cx + 5.0, cy - 5.0), (cx - 5.0, cy + 5.0), 1.6, theme::DIM);
    hit(s, close, Target::PrefsClose);
    let side = if narrow { 16.0 } else { 28.0 };
    let body = Rect::new(r.x + sw + side, r.y + head, r.w - sw - side - side.min(20.0), r.h - head - 16.0);
    let named = Style::new(if narrow { 15.0 } else { 20.0 }, Weight::Bold, theme::TEXT);
    let slide = ease(s, key(K_PAGE, 0), 0.0, 0.0, 0.002);
    let content = p.mark();
    p.text(
        body.x,
        body.y + if narrow { 34.0 } else { 24.0 },
        named,
        settings::PAGES[page.min(settings::PAGES.len() - 1)],
    );
    let ports = s.desk.as_ref().map(|d| (d.ports(), d.known())).unwrap_or_default();
    let mut rows = settings::page(page, &crate::library::roots(), s.out_rate, &s.audio_device(), (&ports.0, ports.1));
    if settings::PAGES.get(page) == Some(&"Collection") {
        rows.extend(settings::health(s.health));
    }
    if settings::PAGES.get(page) == Some(&"Controllers") {
        controller_rows(s, &mut rows);
    }
    if s.skins.looked_for != s.prefs {
        s.skins.looked_for = s.prefs;
        s.skins.look_again();
    }
    if let Some(n) = s.skins.listing
        && let Some(at) = rows.iter().position(|r| matches!(r, Row::Folder(f) if *f == n))
    {
        let many = s.skins.looked.get(usize::from(n)).map_or(0, |l| l.files.len().min(FILES_SHOWN));
        rows.splice(at + 1..at + 1, (0..many).map(|i| Row::File(n, i as u16)));
    }
    if page == 0 {
        sound_rows(s, &mut rows);
    }
    if page == 3 {
        key_rows(s, &mut rows);
    }
    let top = body.y + 50.0;
    let bottom = body.y + body.h;
    let total: f32 = rows.iter().map(|row| row_h(p, row, narrow, body.w)).sum();
    s.prefs_max = (total - (bottom - top)).max(0.0);
    s.prefs_scroll.max = s.prefs_max;
    let dt = s.prefs_motion.dt;
    s.prefs_scroll.step(dt);
    let scrolled = s.prefs_scroll.shown(p.scale());
    hit(s, Rect::new(body.x, top, body.w, bottom - top), Target::PrefsScroll);
    // Only rows wholly inside the card are drawn, so none spills over its edge.
    let mut y = top - scrolled;
    let (calm, left) = (s.settings.on(Opt::Calm), s.prefs_max - scrolled);
    for (i, row) in rows.iter().enumerate() {
        let rh = row_h(p, row, narrow, body.w);
        if y >= top - 0.5 && y + rh <= bottom + 0.5 {
            let at = p.mark();
            row_at(p, s, Rect::new(body.x, y, body.w, 0.0), row, narrow);
            // Near an edge with more of the page past it a row fades and sinks, the next ones a little later.
            if !calm {
                let reach = REVEAL + (i % 3) as f32 * 6.0;
                let over = (y - top + (reach - scrolled).max(0.0)) / reach;
                let under = (bottom - y - rh + (reach - left).max(0.0)) / reach;
                let k = over.min(under).clamp(0.0, 1.0);
                let k = k * k * (3.0 - 2.0 * k);
                p.fade_since(at, (0.0, (1.0 - k) * RISE), k);
            }
        }
        y += rh;
    }
    if s.prefs_max > 0.0 {
        // Where the page is scrolled to.
        let track = bottom - top;
        let th = (track * track / total).max(24.0);
        let ty = top + (track - th) * scrolled.clamp(0.0, s.prefs_max) / s.prefs_max;
        p.rect(r.x + r.w - 6.0, ty, 3.0, th, 1.5, fade(theme::DIM, 0x80));
    }
    // The page comes in from the side its tab lies on, fading up as it settles.
    let shift = slide * SLIDE;
    p.fade_since(content, if narrow { (shift, 0.0) } else { (0.0, shift) }, 1.0 - slide.abs());
    p.fade_since(card, (0.0, (1.0 - opened) * 16.0), opened);
    choices(p, s, w, h);
}

/// The Sound page's outputs, each with its hold-back, the button that lines them all up, and the microphone.
fn sound_rows(s: &mut State, rows: &mut Vec<Row>) {
    s.outputs.get_or_insert_with(|| djsugar_engine::output_devices().into_iter().map(|d| d.name).collect());
    s.take_route_states();
    use djsugar_engine::Role;
    let of = |s: &State, keep: &dyn Fn(Role) -> bool| -> Vec<Row> {
        (0..s.outs.len()).filter(|&i| keep(s.outs[i].role)).map(|i| Row::Route(i as u8)).collect()
    };
    rows.push(Row::Heading("MAIN OUTPUT"));
    rows.extend(of(s, &|r| r == Role::Master));
    rows.push(Row::Heading("HEADPHONES"));
    let phones = of(s, &|r| r == Role::Headphones);
    if phones.is_empty() {
        rows.push(Row::Info("Headphones", "Off".into()));
        rows.push(Row::Action(Target::PhonesAdd, "Play headphones".into()));
    }
    rows.extend(phones);
    rows.extend([Opt::CueMix, Opt::SplitCue].map(Row::Opt));
    rows.push(Row::Heading("MORE OUTPUTS"));
    rows.extend(of(s, &|r| r != Role::Master && r != Role::Headphones));
    if s.outs.len() < 8 {
        rows.push(Row::Action(Target::RouteAdd, "Add an output".into()));
    }
    if crate::state::clock_choices(&s.outs).len() > 1 {
        let auto = djsugar_engine::clock_device(&djsugar_engine::AudioSetup {
            routes: s
                .outs
                .iter()
                .map(|o| djsugar_engine::Route { role: o.role, device: o.device.clone(), pair: o.pair })
                .collect(),
            ..Default::default()
        })
        .to_owned();
        let clock = match crate::settings::clock_output() {
            Some(d) => device_label(&d).to_owned(),
            None => format!("Automatic ({})", device_label(&auto)),
        };
        rows.push(Row::Clock(clock));
    }
    let label = if s.calibrating.is_some() { "Listening…" } else { "Line them all up" };
    rows.push(Row::Action(Target::Calibrate, label.into()));
    if let Some(note) = &s.calibrated {
        rows.push(Row::Info("Lined up", note.clone()));
    }
    let heard: Vec<String> = s
        .output_timings()
        .iter()
        .map(|t| {
            let own = if t.lined_up { "" } else { ", not lined up" };
            format!("{} {:.0} ms{own}", role_label(t.role), t.heard * 1000.0)
        })
        .collect();
    rows.push(Row::Info("Heard after", heard.join(" · ")));
    let cue = if crate::settings::cue_aligned() { "Headphones wait for the mains" } else { "Headphones play at once" };
    rows.push(Row::Action(Target::CueAligned, cue.into()));
    rows.push(Row::Heading("MICROPHONE"));
    let mic = match crate::settings::mic_device() {
        None => "Off".to_owned(),
        Some(d) if d.is_empty() => "The system's".to_owned(),
        Some(d) => d,
    };
    rows.push(Row::Mic(mic));
    rows.extend([Opt::Ducking, Opt::DuckDepth].map(Row::Opt));
}

/// A device's name as shown: the system's own output by what it is.
fn device_label(name: &str) -> &str {
    if name.is_empty() { "The system's output" } else { name }
}

/// An output's channel pair as shown.
fn pair_label(pair: u16) -> String {
    format!("Ch {}-{}", 2 * pair + 1, 2 * pair + 2)
}

/// What an output plays, by name.
pub fn role_label(role: djsugar_engine::Role) -> &'static str {
    use djsugar_engine::Role;
    match role {
        Role::Master => "Main",
        Role::Headphones => "Headphones",
        Role::Booth => "Booth",
        Role::Deck1 => "Deck 1",
        Role::Deck2 => "Deck 2",
        Role::Deck3 => "Deck 3",
        Role::Deck4 => "Deck 4",
        Role::Sampler => "Sampler",
    }
}

/// An output's row: its mix and device, tapped to change the device; its hold-back with buttons to nudge it,
/// and one to take it away.
fn route_row(p: &mut Painter, s: &mut State, r: Rect, i: usize, (title, small): (Style, Style)) -> f32 {
    let h = 56.0;
    let Some(o) = s.outs.get(i).cloned() else { return h };
    let device = device_label(&o.device);
    let status = s.route_status.get(i).cloned().unwrap_or_default();
    let ms = format!("{:+.0} ms", o.hold * 1000.0);
    let sq = 28.0;
    let mut x = r.x + r.w;
    let square = |p: &mut Painter, s: &mut State, x: &mut f32, t: Target, cap: &str| {
        *x -= sq + 6.0;
        let x = *x;
        let b = Rect::new(x, r.y + 3.0, sq, sq);
        let fill = if s.pressed(t) { theme::PRESSED } else { theme::CONTROL };
        p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, theme::BORDER);
        theme::centred(p, b, Style::new(13.0, Weight::Semibold, theme::TEXT), cap);
        hit(s, b, t);
    };
    // The first output, the main one, stays; its row keeps the place so the columns line up.
    if i > 0 {
        square(p, s, &mut x, Target::RouteDrop(i as u8), "×");
    } else {
        x -= sq + 6.0;
    }
    square(p, s, &mut x, Target::RouteHold(i as u8, true), "+");
    let mw = p.text_width(small, &ms) + 8.0;
    x -= mw;
    p.text_in(x + 4.0, r.y + 22.0, mw, small, &ms);
    square(p, s, &mut x, Target::RouteHold(i as u8, false), "−");
    // Under the hold-back, the level it plays at: green, red near full scale.
    let level = s.route_levels.get(i).copied().unwrap_or(0.0);
    let db = 20.0 * level.max(1e-6).log10();
    let fill = ((db + 48.0) / 48.0).clamp(0.0, 1.0);
    let meter = Rect::new(x, r.y + 44.0, r.x + r.w - 6.0 - x, 5.0);
    p.rect(meter.x, meter.y, meter.w, meter.h, 2.5, theme::RAISED);
    let hot = if db > -1.0 { theme::STEM[1] } else { theme::AUTOMIX };
    if fill > 0.0 {
        p.rect(meter.x, meter.y, meter.w * fill, meter.h, 2.5, hot);
    }
    // Three dropdowns: what it plays, where, and on which channels.
    let ch = pair_label(o.pair);
    let cw = p.text_width(small, &ch) + 30.0;
    x -= cw + 6.0;
    dropdown(p, s, Rect::new(x, r.y + 4.0, cw, 26.0), small, &ch, Target::RouteChannels(i as u8));
    let role = role_label(o.role);
    let rw = (p.text_width(title, role) + 34.0).min((x - r.x) * 0.4);
    let pill = Rect::new(r.x, r.y + 4.0, rw, 26.0);
    dropdown(p, s, pill, title, role, Target::RouteRole(i as u8));
    let field = Rect::new(pill.x + rw + 6.0, pill.y, (x - 6.0 - pill.x - rw - 6.0).max(40.0), 26.0);
    dropdown(p, s, field, title, device, Target::RouteDevice(i as u8));
    p.text_in(r.x + 2.0, r.y + 44.0, meter.x - r.x - 10.0, small, &status);
    p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    h
}

/// How tall a setting with several choices is where they lie under its name, not beside it.
const STACKED: f32 = 92.0;

/// How far apart the lines of a setting's note are.
const NOTE_LINE: f32 = 14.0;

/// The most lines a setting's note takes; the last is cut short past them.
const NOTE_LINES: usize = 3;

/// How tall a row of a page `w` wide is; `narrow`, a setting's choices lie under its name.
fn row_h(p: &Painter, row: &Row, narrow: bool, w: f32) -> f32 {
    match row {
        Row::Opt(o) => {
            let (_, tw, stacked) = opt_room(p, *o, w, narrow);
            let more = (note_lines(p, small_style(), tw, settings::spec(*o).detail) - 1) as f32 * NOTE_LINE;
            if stacked { STACKED + more } else { 52.0 + more }
        }
        Row::Heading(_) => 34.0,
        Row::Info(..)
        | Row::Device(..)
        | Row::Bluetooth(..)
        | Row::Mapping(..)
        | Row::Bind(..)
        | Row::Fixed(..)
        | Row::Mic(..)
        | Row::Country(..)
        | Row::Clock(..)
        | Row::Own(..)
        | Row::Folder(..)
        | Row::File(..)
        | Row::Fx(..) => 44.0,
        Row::Pads(..) => 58.0,
        Row::SkinPick(_) => SKIN_PICK_H,
        Row::SkinCard => skin_card_h(w),
        Row::SkinActions => skin_actions_h(w),
        Row::Route(_) => 56.0,
        Row::Rescan | Row::Look | Row::Picked | Row::Unbind | Row::Action(..) | Row::BindFind | Row::BindAsk => 52.0,
        Row::Updates => updates_h(&crate::update::now()),
        Row::Service(_) => SERVICE_H,
        Row::ModService(_) => MOD_H,
    }
}

/// The update card's parts: the build's head, a found update's card, and its notes' lines.
const HEAD_H: f32 = 70.0;
const CARD_H: f32 = 60.0;
const NOTE_H: f32 = 16.0;
const GROUP_H: f32 = 30.0;

fn card_h(i: &crate::update::Item) -> f32 {
    let bar = if matches!(i.stage, crate::update::Stage::Getting(..)) { 12.0 } else { 0.0 };
    CARD_H + i.notes.len().min(3) as f32 * NOTE_H + bar
}

fn updates_h(st: &crate::update::Status) -> f32 {
    let mut h = HEAD_H + 12.0;
    for tier in crate::update::pick::Tier::ALL {
        let mine: Vec<_> = st.items.iter().filter(|i| i.tier == tier).collect();
        if !mine.is_empty() {
            h += GROUP_H + mine.iter().map(|i| card_h(i) + 8.0).sum::<f32>();
        }
    }
    h
}

/// The About page's updates: this build and the last look with a button to look now; then what was found, by
/// what it needs, each a card with its size, its changes, a bar while it comes, and what to do next.
fn updates_row(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    use crate::update::{Stage, pick, pick::Tier};
    let st = crate::update::now();
    let playing = s.telemetry.decks.iter().any(|d| d.playing);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let big = Style::new(16.0, Weight::Bold, theme::TEXT);
    let small = small_style();
    let label = Style::new(12.0, Weight::Semibold, theme::TEXT);
    // The head: a sugar-pink edge down its left, the version large, the build and the last look under it.
    let head = Rect::new(r.x, r.y + 6.0, r.w, HEAD_H - 6.0);
    p.outlined(head.x, head.y, head.w, head.h, 10.0, theme::RAISED, 1.0, theme::BORDER);
    p.rect(head.x, head.y + 10.0, 3.0, head.h - 20.0, 1.5, theme::ACCENT);
    let version = format!("DJ Sugar {}", env!("CARGO_PKG_VERSION"));
    let bw = 150.0;
    p.text_in(head.x + 16.0, head.y + 26.0, head.w - bw - 32.0, big, &version);
    let checked = match (st.looking, st.checked) {
        (true, _) => "Looking for updates…".to_owned(),
        (false, Some(t)) if st.items.is_empty() && st.error.is_none() => format!("Up to date · {}", pick::ago(now, t)),
        (false, Some(t)) => format!("Looked {}", pick::ago(now, t)),
        (false, None) => "Not looked yet".to_owned(),
    };
    let line = format!("Build {} · {checked}", crate::update::build());
    p.text_in(head.x + 16.0, head.y + 46.0, head.w - bw - 32.0, small, &line);
    let b = Rect::new(head.x + head.w - bw - 12.0, head.y + (head.h - 30.0) * 0.5, bw, 30.0);
    let t = Target::Update(0);
    let fill = if st.looking {
        theme::CONTROL
    } else if s.lit(t) {
        theme::PRESSED
    } else {
        theme::ACCENT
    };
    p.rect(b.x, b.y, b.w, b.h, 15.0, fill);
    theme::centred(p, b, label, if st.looking { "Looking…" } else { "Check for updates" });
    if !st.looking {
        hit(s, b, t);
    }
    let mut y = r.y + HEAD_H + 12.0;
    if let Some(e) = &st.error {
        p.text_in(r.x + 4.0, y - 2.0, r.w, Style::new(11.5, Weight::Regular, rgb(0xff6b6b)), e);
    }
    for tier in Tier::ALL {
        let mine: Vec<_> = st.items.iter().filter(|i| i.tier == tier).collect();
        if mine.is_empty() {
            continue;
        }
        let (name, means) = tier.label();
        let hs = Style::new(11.0, Weight::Bold, theme::ACCENT);
        p.text(r.x + 4.0, y + 20.0, hs, name);
        let nw = p.text_width(hs, name);
        p.text_in(r.x + nw + 14.0, y + 20.0, r.w - nw - 14.0, small, means);
        y += GROUP_H;
        for item in mine {
            let h = card_h(item);
            p.outlined(r.x, y, r.w, h, 10.0, theme::CONTROL, 1.0, theme::BORDER);
            let size = if item.size > 0 { pick::size(item.size) } else { String::new() };
            let (cap, act): (String, Option<Target>) = match (&item.stage, tier) {
                (Stage::Done, _) => ("Updated".into(), None),
                (Stage::Back(_), _) => ("Kept the last".into(), None),
                (Stage::Failed(_), Tier::Reinstall) => ("Try again".into(), Some(Target::Update(2))),
                (Stage::Getting(d, a), _) if *a > 0 => (format!("{}%", d * 100 / a), None),
                (Stage::Getting(..), _) => ("Getting…".into(), None),
                (Stage::Waiting(why), _) => ((*why).into(), (tier == Tier::Reinstall).then_some(Target::Update(2))),
                (Stage::Failed(_), Tier::Live) => ("Try again".into(), Some(Target::Update(0))),
                (Stage::Ready, Tier::Restart) if playing => ("Restart when no deck plays".into(), None),
                (Stage::Ready, Tier::Restart) => ("Restart to finish".into(), Some(Target::Update(1))),
                (Stage::Found, Tier::Restart) => ("Get".into(), Some(Target::Update(0))),
                (_, Tier::Reinstall) => match crate::update::way(item.file.is_some()) {
                    pick::How::Manager(by, _) => (format!("Update in {by}"), None),
                    pick::How::Page => ("Open the release".into(), Some(Target::Update(2))),
                    _ if playing && item.stage == Stage::Ready => ("Install when no deck plays".into(), None),
                    _ if item.stage == Stage::Ready => ("Install update".into(), Some(Target::Update(2))),
                    _ => ("Download".into(), Some(Target::Update(2))),
                },
                (Stage::Failed(_), _) => ("Try again".into(), Some(Target::Update(0))),
                _ => ("Comes by itself".into(), Some(Target::Update(0))),
            };
            let cw = (p.text_width(label, &cap) + 28.0).max(96.0);
            let c = Rect::new(r.x + r.w - cw - 12.0, y + 14.0, cw, 28.0);
            match act {
                Some(t) => {
                    p.rect(c.x, c.y, c.w, c.h, 14.0, if s.lit(t) { theme::PRESSED } else { theme::ACCENT });
                    hit(s, c, t);
                }
                None if item.stage == Stage::Done => p.rect(c.x, c.y, c.w, c.h, 14.0, fade(rgb(0x30d158), 0x40)),
                None => p.outlined(c.x, c.y, c.w, c.h, 14.0, theme::RAISED, 1.0, theme::BORDER),
            }
            theme::centred(p, c, label, &cap);
            let tw = r.w - cw - 40.0;
            p.text_in(r.x + 14.0, y + 26.0, tw, Style::new(14.0, Weight::Semibold, theme::TEXT), &item.name);
            let why = match (&item.stage, crate::update::way(item.file.is_some())) {
                (Stage::Failed(e) | Stage::Back(e), _) => format!("{size} · {e}"),
                (_, pick::How::Manager(_, command)) if tier == Tier::Reinstall && !command.is_empty() => command.into(),
                _ => size,
            };
            p.text_in(r.x + 14.0, y + 44.0, tw, small, &why);
            let mut ny = y + CARD_H - 2.0;
            for n in item.notes.iter().take(3) {
                p.text_in(r.x + 14.0, ny, r.w - 28.0, small, &format!("· {n}"));
                ny += NOTE_H;
            }
            if let Stage::Getting(d, a) = item.stage {
                let bar = Rect::new(r.x + 14.0, y + h - 14.0, r.w - 28.0, 4.0);
                p.rect(bar.x, bar.y, bar.w, bar.h, 2.0, theme::RAISED);
                let k = if a > 0 { (d as f32 / a as f32).min(1.0) } else { 0.1 };
                p.rect(bar.x, bar.y, bar.w * k, bar.h, 2.0, theme::ACCENT);
            }
            y += h + 8.0;
        }
    }
    y - r.y
}

/// A button on a row of its own.
fn button(p: &mut Painter, s: &mut State, r: Rect, t: Target, label: &str) -> f32 {
    let b = Rect::new(r.x, r.y + 12.0, 170.0, 28.0);
    let down = s.lit(t);
    p.outlined(b.x, b.y, b.w, b.h, 6.0, if down { theme::PRESSED } else { theme::CONTROL }, 1.0, theme::BORDER);
    theme::centred(p, b, Style::new(12.0, Weight::Semibold, theme::TEXT), label);
    hit(s, b, t);
    52.0
}

/// The keyboard page as searched: rows whose action or key holds the words, under the headings left with any,
/// and the question under the key being moved.
pub fn key_rows(s: &State, rows: &mut Vec<Row>) {
    let words = s.capture.find.trim().to_lowercase();
    let has = |t: &str| t.to_lowercase().contains(&words);
    let shown = |a: char| settings::key_of(&s.binds, a).map(Chord::shown).unwrap_or_default();
    if !words.is_empty() {
        rows.retain(|r| match r {
            Row::Bind(a, what) => has(what) || has(&shown(*a)),
            Row::Fixed(k, what) => has(k) || has(what),
            _ => true,
        });
        let empty: Vec<bool> = (0..rows.len())
            .map(|i| {
                matches!(rows[i], Row::Heading(_)) && !matches!(rows.get(i + 1), Some(Row::Bind(..) | Row::Fixed(..)))
            })
            .collect();
        let mut i = 0;
        rows.retain(|_| {
            i += 1;
            !empty[i - 1]
        });
    }
    let asking = s.capture.clash.map(|c| c.0).or(s.binding.filter(|_| s.capture.refused.is_some()));
    if let Some(at) = asking.and_then(|a| rows.iter().position(|r| matches!(r, Row::Bind(b, _) if *b == a))) {
        rows.insert(at + 1, Row::BindAsk);
    }
    rows.insert(0, Row::BindFind);
}

/// A key's chord as chips, right-aligned to `right`; the left edge they reach.
fn chips(p: &mut Painter, right: f32, y: f32, parts: &[String], edge: u32) -> f32 {
    let st = Style::new(12.0, Weight::Semibold, theme::TEXT);
    let mut x = right;
    for (i, part) in parts.iter().enumerate().rev() {
        let w = (p.text_width(st, part) + 14.0).max(26.0);
        x -= w;
        p.outlined(x, y, w, 26.0, 6.0, theme::CONTROL, 1.0, edge);
        theme::centred(p, Rect::new(x, y, w, 26.0), st, part);
        if i > 0 && !cfg!(target_os = "macos") {
            x -= 14.0;
            theme::centred(p, Rect::new(x, y, 14.0, 26.0), small_style(), "+");
        } else {
            x -= 4.0;
        }
    }
    x
}

/// The controllers page's rows that change as devices come and go: the mapping picker while one is being set up,
/// else the Bluetooth devices under their switch and how each deck's timecode input stands.
fn controller_rows(s: &mut State, rows: &mut Vec<Row>) {
    let Some(desk) = s.desk.as_ref() else { return };
    if let Some(port) = s.ctl_pick.clone() {
        let picked = match desk.picked(&port) {
            djsugar_controllers::MappingChoice::File(f) => Some(f),
            djsugar_controllers::MappingChoice::Off => Some(String::new()),
            _ => None,
        };
        *rows = settings::mapping_rows(&port, desk.auto_mapping(&port), &desk.mappings(), picked.as_deref());
        return;
    }
    let (status, found) = desk.bluetooth();
    let mut bt: Vec<Row> = found.into_iter().map(|(name, state)| Row::Bluetooth(name, state)).collect();
    if !status.is_empty() {
        bt.push(Row::Info("Looking", status));
    } else if cfg!(not(target_os = "android")) {
        bt.push(Row::Info("Bluetooth MIDI", "Pair it in the system's Bluetooth settings".into()));
    }
    if let Some(at) = rows.iter().position(|r| matches!(r, Row::Opt(settings::Opt::BleAuto))) {
        rows.splice(at + 1..at + 1, bt);
    }
    let own: Vec<Row> = desk.own().into_iter().enumerate().map(|(i, m)| Row::Own(i as u16, m.name)).collect();
    if let Some(at) = rows.iter().position(|r| matches!(r, Row::Heading("MY MAPPINGS"))) {
        rows.splice(at + 1..at + 1, own);
    }
    if s.settings.on(settings::Opt::Vinyl)
        && let Some(at) = rows.iter().position(|r| matches!(r, Row::Opt(settings::Opt::VinylSwap)))
    {
        let [a, b] = s.vinyl_status().map(|v| if v.is_empty() { "No input".to_owned() } else { v });
        rows.splice(at + 1..at + 1, [Row::Info("Deck A reads", a), Row::Info("Deck B reads", b)]);
    }
}

/// A label with its value at the right, each cut short where the other needs the room.
fn info(p: &mut Painter, r: Rect, title: Style, small: Style, label: &str, value: &str) -> f32 {
    let h = 44.0;
    let vw = p.text_width(small, value).min(r.w * 0.6);
    p.text_in(r.x, r.y + 27.0, r.w - vw - 12.0, title, label);
    p.text_in(r.x + r.w - vw, r.y + 27.0, vw, small, value);
    p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    h
}

/// The skin pickers' rows, and the preview card at its widest.
const SKIN_PICK_H: f32 = 60.0;
const SKIN_CARD_W: f32 = 520.0;
/// How wide the actions' row must be for the most buttons it can have and the link on one line.
const SKIN_ACTIONS_W: f32 = 700.0;

/// The actions' row: one line, or narrower two, the link on the second.
fn skin_actions_h(w: f32) -> f32 {
    if w >= SKIN_ACTIONS_W { 56.0 } else { 94.0 }
}

fn skin_card_h(w: f32) -> f32 {
    w.min(SKIN_CARD_W) * 9.0 / 16.0 * 0.62 + 28.0
}

/// What a part's skin is: who made it and whether it came with the app.
fn skin_note(w: &crate::skin::store::Worn) -> String {
    let came = if w.imported() { "Imported" } else { "Built in" };
    match w.skin.author.trim() {
        "" => came.to_owned(),
        by => format!("{came} \u{b7} by {by}"),
    }
}

/// A part's skin as a menu of every skin it can wear, its colours beside its name.
fn skin_pick_row(p: &mut Painter, s: &mut State, r: Rect, part: u8, (title, small): (Style, Style)) -> f32 {
    let w = s.skins.worn(crate::skin::Part::BOTH[usize::from(part.min(1))]);
    let (name, inks, note) =
        (w.skin.name.clone(), w.skin.swatch(crate::skin::Part::BOTH[usize::from(part.min(1))]), skin_note(w));
    let fw = (r.w * 0.55).min(320.0);
    let words = r.w - fw - 16.0;
    p.text_in(r.x, r.y + 25.0, words, title, ["DJ screens", "Player"][usize::from(part.min(1))]);
    p.text_in(r.x, r.y + 43.0, words, small, &note);
    let field = Rect::new(r.x + r.w - fw, r.y + 14.0, fw, 32.0);
    dropdown_inked(p, s, field, title, &name, Target::SkinPick(part), Some(inks));
    p.rect(r.x, r.y + SKIN_PICK_H - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    SKIN_PICK_H
}

/// The DJ screens' skin as a card: its preview picture, or two decks and a mixer drawn in its colours.
fn skin_card(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    let h = skin_card_h(r.w);
    let card = Rect::new(r.x, r.y + 14.0, r.w.min(SKIN_CARD_W), h - 28.0);
    let w = &s.skins.dj;
    match &w.skin.preview {
        Some(pic) => {
            use std::hash::{Hash, Hasher};
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            ("skin preview", &w.id, s.skins.rev).hash(&mut hs);
            let key = hs.finish() | 1;
            let want = card.w / card.h;
            let (pw, ph) = (pic.w as f32, pic.h as f32);
            let cut = if pw / ph > want {
                let cw = ph * want;
                [((pw - cw) * 0.5) as u16, 0, cw as u16, pic.h as u16]
            } else {
                let ch = pw / want;
                [0, ((ph - ch) * 0.5) as u16, pic.w as u16, ch as u16]
            };
            let at = (card.x, card.y, card.w, card.h);
            if !p.picture_cut(key, cut, at, 0.0, rgb(0xffffff)) {
                p.pictures.set(key, pic.w as usize, pic.h as usize, &pic.rgba);
                p.picture_cut(key, cut, at, 0.0, rgb(0xffffff));
            }
        }
        None => mini_decks(p, &w.skin.dj, card),
    }
    p.outlined(card.x, card.y, card.w, card.h, 8.0, 0, 1.0, theme::BORDER);
    h
}

/// Two decks and a mixer between them, with waveforms over them, in a DJ look's own colours.
fn mini_decks(p: &mut Painter, look: &crate::skin::Look, c: Rect) {
    let ink = |k: &str| theme::as_is(look.colour(crate::skin::Part::Dj, k).unwrap_or(0));
    p.rect(c.x, c.y, c.w, c.h, 8.0, ink("background"));
    let pad = c.h * 0.07;
    let wave = Rect::new(c.x + pad, c.y + pad, c.w - 2.0 * pad, c.h * 0.26);
    p.rect(wave.x, wave.y, wave.w, wave.h, 4.0, ink("well"));
    let bands = ["wave.low", "wave.mid", "wave.high", "wave.top"];
    let bars = 48;
    let bw = wave.w / bars as f32;
    for i in 0..bars {
        let v = (i as f32 * 0.7).sin().abs() * 0.6 + (i as f32 * 0.23).cos().abs() * 0.4;
        for (k, band) in bands.iter().enumerate() {
            let bh = wave.h * 0.8 * v * (1.0 - k as f32 * 0.22);
            p.rect(wave.x + i as f32 * bw, wave.y + (wave.h - bh) / 2.0, (bw - 1.0).max(1.0), bh, 0.0, ink(band));
        }
    }
    let top = wave.y + wave.h + pad;
    let (dh, mw) = (c.y + c.h - pad - top, c.w * 0.2);
    let dw = (c.w - 2.0 * pad - mw - 2.0 * pad) / 2.0;
    for (k, deck) in ["deck.a", "deck.b"].into_iter().enumerate() {
        let x = c.x + pad + k as f32 * (dw + mw + 2.0 * pad);
        p.rect(x, top, dw, dh, 6.0, ink("panel"));
        p.rect(x, top, dw, 4.0, 2.0, ink(deck));
        let jog = dh * 0.32;
        let (jx, jy) = (x + dw * 0.32, top + dh * 0.55);
        p.rect(jx - jog, jy - jog, jog * 2.0, jog * 2.0, jog, ink("control"));
        p.rect(jx - jog * 0.25, jy - jog * 0.25, jog * 0.5, jog * 0.5, jog * 0.25, ink(deck));
        for b in 0..2 {
            let bx = x + dw * 0.66;
            let by = top + dh * (0.3 + b as f32 * 0.32);
            p.rect(bx, by, dw * 0.26, dh * 0.2, 4.0, if b == 0 { ink("accent") } else { ink("raised") });
        }
    }
    let mx = c.x + pad + dw + pad;
    p.rect(mx, top, mw, dh, 6.0, ink("panel"));
    for (k, deck) in ["deck.a", "deck.b"].into_iter().enumerate() {
        let fx = mx + mw * (0.3 + k as f32 * 0.4);
        p.rect(fx - 1.5, top + dh * 0.15, 3.0, dh * 0.55, 1.5, ink("well"));
        p.rect(fx - 6.0, top + dh * 0.35, 12.0, 6.0, 2.0, ink(deck));
    }
    p.rect(mx + mw * 0.2, top + dh * 0.82, mw * 0.6, 3.0, 1.5, ink("well"));
    p.rect(mx + mw * 0.45, top + dh * 0.82 - 3.5, 8.0, 10.0, 2.0, ink("text"));
}

/// Import, Export and Delete for the skins worn, Default for both, and the way to more skins in Extra.
fn skin_actions(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    let st = Style::new(12.0, Weight::Semibold, theme::TEXT);
    let (dj, player) = (&s.skins.dj, &s.skins.player);
    let same = dj.id == player.id;
    let mut buttons: Vec<(String, Target, bool)> = vec![("Import".into(), Target::SkinImport, false)];
    if same {
        buttons.push(("Export".into(), Target::SkinExport(0), false));
    } else {
        buttons.push(("Export DJ".into(), Target::SkinExport(0), false));
        buttons.push(("Export player".into(), Target::SkinExport(1), false));
    }
    // One Delete, for the DJ screens' skin when it is the user's, else the player's; it names the skin to ask.
    if let Some((k, w)) = [dj, player].into_iter().enumerate().find(|(_, w)| w.imported()) {
        let sure = s.skin_sure.as_deref() == Some(w.id.as_str());
        let name: String = w.skin.name.chars().take(16).collect();
        let label = if sure { format!("Delete {name}?") } else { "Delete".into() };
        buttons.push((label, Target::SkinDelete(k as u8), sure));
    }
    buttons.push(("Back to Default".into(), Target::SkinReset, false));
    let more = "Get more skins \u{203a}";
    let link = Style::new(12.5, Weight::Semibold, theme::ACCENT);
    let lw = p.text_width(link, more) + 8.0;
    let (mut x, mut y) = (r.x, r.y + 12.0);
    for (label, t, sure) in buttons {
        let bw = (p.text_width(st, &label) + 26.0).min(r.w);
        if x > r.x && x + bw > r.x + r.w {
            (x, y) = (r.x, y + 38.0);
        }
        let b = Rect::new(x, y, bw, 30.0);
        let fill = if sure {
            theme::ACCENT
        } else if s.pressed(t) {
            theme::PRESSED
        } else {
            theme::CONTROL
        };
        p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, theme::BORDER);
        theme::centred(p, b, st, &label);
        hit(s, b, t);
        x += bw + 8.0;
    }
    // Narrow, the link sits under the buttons, or after them on the second line they wrapped onto.
    let b = if r.w >= SKIN_ACTIONS_W || y > r.y + 12.0 {
        Rect::new(r.x + r.w - lw, y, lw, 30.0)
    } else {
        Rect::new(r.x - 4.0, y + 38.0, lw, 30.0)
    };
    if s.pressed(Target::SkinsMore) {
        p.rect(b.x, b.y, b.w, b.h, 6.0, theme::PRESSED);
    }
    p.text(b.x + 4.0, b.y + 19.5, link, more);
    hit(s, b, Target::SkinsMore);
    let h = skin_actions_h(r.w);
    p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    h
}

/// One of the user's folders: what it is for, how many files it holds and how many were skipped, and Open.
fn folder_row(p: &mut Painter, s: &mut State, r: Rect, n: u8) -> f32 {
    let Some(&(_, name, title)) = crate::mods::folders::FOLDERS.get(usize::from(n)) else { return 0.0 };
    let seen = s.skins.looked.get(usize::from(n));
    let mut note = format!("{name} \u{b7} {}", seen.map_or(0, |l| l.count));
    if let Some((file, why)) = seen.and_then(|l| l.skipped.first()) {
        note += &format!(" \u{b7} skipped {file}: {why}");
    }
    let bw = 72.0;
    let open = s.skins.listing == Some(n);
    let title = format!("{} {title}", if open { "\u{25be}" } else { "\u{25b8}" });
    let words = Rect::new(r.x, r.y, r.w - bw - 8.0, r.h);
    info(p, words, Style::new(13.0, Weight::Regular, theme::TEXT), small_style(), &title, &note);
    hit(s, Rect::new(words.x, words.y, words.w, 44.0), Target::FolderList(n));
    small_button(p, s, Rect::new(r.x + r.w - bw, r.y + 8.0, bw, 28.0), "Open", Target::FolderOpen(n));
    44.0
}

/// The most files of one folder the Files page lists.
const FILES_SHOWN: usize = 200;

/// One file of an opened folder: its name, and Export.
fn file_row(p: &mut Painter, s: &mut State, r: Rect, n: u8, i: u16) -> f32 {
    let Some(file) = s.skins.looked.get(usize::from(n)).and_then(|l| l.files.get(usize::from(i))) else { return 0.0 };
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bw = 72.0;
    let words = Rect::new(r.x + 18.0, r.y, r.w - bw - 26.0, r.h);
    info(p, words, Style::new(12.5, Weight::Regular, theme::TEXT), small_style(), &name, "");
    small_button(p, s, Rect::new(r.x + r.w - bw, r.y + 8.0, bw, 28.0), "Export", Target::FileExport(n, i));
    44.0
}

/// A small outlined button with a word on it.
fn small_button(p: &mut Painter, s: &mut State, b: Rect, word: &str, t: Target) {
    p.outlined(b.x, b.y, b.w, b.h, 6.0, if s.pressed(t) { theme::PRESSED } else { theme::CONTROL }, 1.0, theme::BORDER);
    theme::centred(p, b, Style::new(12.0, Weight::Semibold, theme::TEXT), word);
    hit(s, b, t);
}

/// The look of the small words under a row's name.
fn small_style() -> Style {
    Style::new(11.5, Weight::Regular, theme::DIM)
}

/// How long in bytes the first line of `text` is that fits `max` wide: up to the last space that fits, or as
/// many letters as fit where one word is wider than the line.
fn note_line(p: &Painter, style: Style, max: f32, text: &str) -> usize {
    if p.text_width(style, text) <= max {
        return text.len();
    }
    // Measured only at the ends of words, so a long note costs a few widths, not one per letter.
    let mut fit = 0;
    for (i, _) in text.match_indices(' ') {
        if p.text_width(style, &text[..i]) > max {
            break;
        }
        fit = i;
    }
    if fit > 0 {
        return fit;
    }
    let first = text.chars().next().map_or(0, char::len_utf8);
    text.char_indices()
        .map(|(i, _)| i)
        .take_while(|&i| p.text_width(style, &text[..i]) <= max)
        .last()
        .unwrap_or(0)
        .max(first)
}

/// How many lines a setting's note takes `max` wide, at most [`NOTE_LINES`].
fn note_lines(p: &Painter, style: Style, max: f32, text: &str) -> usize {
    let (mut rest, mut n) = (text, 1);
    while n < NOTE_LINES {
        let cut = note_line(p, style, max, rest);
        if cut >= rest.len() {
            break;
        }
        rest = rest[cut..].trim_start();
        n += 1;
    }
    n
}

/// A setting's note from `baseline` down, line under line, the last cut short if it still runs on.
fn note(p: &mut Painter, (x, baseline): (f32, f32), max: f32, style: Style, text: &str) {
    let mut rest = text;
    for n in 0..NOTE_LINES {
        let cut = if n + 1 == NOTE_LINES { rest.len() } else { note_line(p, style, max, rest) };
        p.text_in(x, baseline + n as f32 * NOTE_LINE, max, style, &rest[..cut]);
        rest = rest[cut..].trim_start();
        if rest.is_empty() {
            break;
        }
    }
}

/// A setting's control width, the width left for its name and note, and whether the control lies under them.
fn opt_room(p: &Painter, o: Opt, w: f32, narrow: bool) -> (f32, f32, bool) {
    let spec = settings::spec(o);
    let stacked = narrow && !matches!(spec.kind, Kind::Switch);
    let cw = match spec.kind {
        _ if stacked => w,
        Kind::Switch => 38.0,
        Kind::Segmented(c) => c.iter().map(|t| p.text_width(small_style(), t) + 24.0).sum::<f32>().min(w * 0.5),
        Kind::Menu(_) => 160.0f32.min(w * 0.5),
    };
    (cw, if stacked { w } else { w - cw - 16.0 }, stacked)
}

fn row_at(p: &mut Painter, s: &mut State, r: Rect, row: &Row, narrow: bool) -> f32 {
    let title = Style::new(13.0, Weight::Regular, theme::TEXT);
    let small = small_style();
    match row {
        Row::Heading(t) => {
            p.text(r.x, r.y + 26.0, Style::new(11.0, Weight::Semibold, theme::DIM), t);
            34.0
        }
        Row::Device(i, label, value) => {
            // Its name, the mapping it plays as a menu, and the editor for it.
            let ew = 64.0;
            let dw = (r.w * 0.45).min(300.0);
            p.text_in(r.x, r.y + 27.0, r.w - dw - ew - 24.0, title, label);
            let d = Rect::new(r.x + r.w - dw - ew - 8.0, r.y + 8.0, dw, 28.0);
            dropdown(p, s, d, title, value, Target::CtlMenu(*i));
            let e = Rect::new(r.x + r.w - ew, r.y + 8.0, ew, 28.0);
            let fill = if s.pressed(Target::CtlEdit(*i)) { theme::PRESSED } else { theme::CONTROL };
            p.outlined(e.x, e.y, e.w, e.h, 6.0, fill, 1.0, theme::ACCENT);
            theme::centred(p, e, Style::new(12.0, Weight::Semibold, theme::TEXT), "Edit");
            hit(s, e, Target::CtlEdit(*i));
            p.rect(r.x, r.y + 43.0, r.w, 1.0, 0.0, theme::SEPARATOR);
            44.0
        }
        Row::Own(i, name) => {
            let sure = s.ctl_sure.is_some()
                && s.desk.as_ref().and_then(|d| d.own().into_iter().nth(usize::from(*i))).map(|m| m.id) == s.ctl_sure;
            let del = if sure { "Delete?" } else { "Delete" };
            let st = Style::new(12.0, Weight::Semibold, theme::TEXT);
            let bw = 72.0;
            p.text_in(r.x, r.y + 27.0, r.w - 2.0 * bw - 24.0, title, name);
            for (k, (label, t, on)) in
                [("Export", Target::MapExport(*i), false), (del, Target::MapDelete(*i), sure)].into_iter().enumerate()
            {
                let b = Rect::new(r.x + r.w - (2 - k) as f32 * (bw + 6.0) + 6.0, r.y + 8.0, bw, 28.0);
                let fill = if on {
                    theme::ACCENT
                } else if s.pressed(t) {
                    theme::PRESSED
                } else {
                    theme::CONTROL
                };
                p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, theme::BORDER);
                theme::centred(p, b, st, label);
                hit(s, b, t);
            }
            p.rect(r.x, r.y + 43.0, r.w, 1.0, 0.0, theme::SEPARATOR);
            44.0
        }
        Row::SkinPick(part) => skin_pick_row(p, s, r, *part, (title, small)),
        Row::SkinCard => skin_card(p, s, r),
        Row::SkinActions => skin_actions(p, s, r),
        Row::Folder(n) => folder_row(p, s, r, *n),
        Row::File(n, i) => file_row(p, s, r, *n, *i),
        Row::Bluetooth(label, value) => info(p, r, title, small, label, value),
        Row::Mapping(i, name, picked) => {
            hit(s, Rect::new(r.x, r.y, r.w, 44.0), Target::CtlMapping(*i));
            info(p, r, title, small, name, if *picked { "In use" } else { "" })
        }
        Row::Look => button(p, s, r, Target::CtlLook, "Look again"),
        Row::Picked => button(p, s, r, Target::CtlPicked, "Done"),
        Row::Info(label, value) => info(p, r, title, small, label, value),
        Row::Pads(d, bank) => pads_row(p, s, r, small, usize::from(*d), usize::from(*bank)),
        Row::Fx(d, slot) => {
            let (d, slot) = (usize::from(*d), usize::from(*slot));
            let kind = s.fx[d].0[slot].0;
            let name = djsugar_engine::effect_name(f64::from(kind));
            hit(s, Rect::new(r.x, r.y, r.w, 44.0), Target::PrefFx(d as u8, slot as u8));
            let label = ["Effect 1", "Effect 2", "Effect 3"][slot];
            info(p, r, title, small, label, if name.is_empty() { "Empty" } else { name })
        }
        Row::Route(i) => route_row(p, s, r, usize::from(*i), (title, small)),
        Row::Action(t, label) => button(p, s, r, *t, label),
        Row::Mic(device) => picker(p, s, r, title, "Microphone", device, Target::MicPick),
        Row::Country(name) => picker(p, s, r, title, "Trends of", name, Target::CountryPick),
        Row::Clock(device) => picker(p, s, r, title, "Keep in step with", device, Target::ClockPick),

        Row::Bind(action, what) => {
            let action = *action;
            let waiting = s.binding == Some(action);
            let key = settings::key_of(&s.binds, action);
            let moved = s.binds.iter().any(|b| b.0 == action);
            let edge = if waiting || moved { theme::ACCENT } else { theme::BORDER };
            let st = Style::new(12.0, Weight::Semibold, theme::TEXT);
            let left = if waiting {
                let esc = Rect::new(r.x + r.w - 44.0, r.y + 9.0, 44.0, 26.0);
                p.outlined(esc.x, esc.y, esc.w, esc.h, 6.0, theme::CONTROL, 1.0, theme::BORDER);
                theme::centred(p, esc, st, "Esc");
                hit(s, esc, Target::BindEscape);
                let held = s.capture.pending.map(Chord::shown);
                let cap = held.as_deref().unwrap_or("Press a key or combination");
                let w = p.text_width(st, cap) + 20.0;
                let b = Rect::new(esc.x - 8.0 - w, r.y + 9.0, w, 26.0);
                p.outlined(b.x, b.y, b.w, b.h, 6.0, theme::PRESSED, 1.0, edge);
                theme::centred(p, b, st, cap);
                hit(s, b, Target::Bind(action));
                b.x
            } else if let Some(k) = key {
                let clear = Rect::new(r.x + r.w - 26.0, r.y + 9.0, 26.0, 26.0);
                theme::centred(p, clear, small_style(), "×");
                hit(s, clear, Target::BindClear(action));
                let x = chips(p, clear.x - 6.0, r.y + 9.0, &k.chips(), edge);
                hit(s, Rect::new(x, r.y + 9.0, clear.x - 6.0 - x, 26.0), Target::Bind(action));
                x
            } else {
                let b = Rect::new(r.x + r.w - 96.0, r.y + 9.0, 96.0, 26.0);
                p.outlined(b.x, b.y, b.w, b.h, 6.0, theme::CONTROL, 1.0, edge);
                theme::centred(p, b, st, "None");
                hit(s, b, Target::Bind(action));
                b.x
            };
            p.text_in(r.x, r.y + 27.0, left - r.x - 12.0, title, what);
            p.rect(r.x, r.y + 43.0, r.w, 1.0, 0.0, theme::SEPARATOR);
            44.0
        }
        Row::BindAsk => {
            let st = Style::new(12.0, Weight::Semibold, theme::TEXT);
            if let Some((_, chord, holder)) = s.capture.clash {
                let ask = format!("{} is on {}", chord.shown(), settings::bind_name(holder));
                p.text_in(r.x, r.y + 30.0, r.w - 260.0, small, &ask);
                for (i, (t, label)) in
                    [(Target::BindSwap, "Swap"), (Target::BindTake, "Take it"), (Target::BindKeep, "Cancel")]
                        .into_iter()
                        .enumerate()
                {
                    let b = Rect::new(r.x + r.w - 246.0 + i as f32 * 84.0, r.y + 12.0, 78.0, 28.0);
                    let fill = if s.pressed(t) { theme::PRESSED } else { theme::CONTROL };
                    p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, theme::BORDER);
                    theme::centred(p, b, st, label);
                    hit(s, b, t);
                }
            } else if let Some(c) = s.capture.refused {
                p.text_in(r.x, r.y + 30.0, r.w, small, &format!("{} belongs to the system: press another", c.shown()));
            }
            52.0
        }
        Row::BindFind => {
            let b = Rect::new(r.x, r.y + 10.0, r.w.min(360.0), 32.0);
            let edge = if s.capture.finding { theme::ACCENT } else { theme::BORDER };
            p.outlined(b.x, b.y, b.w, b.h, 8.0, theme::CONTROL, 1.0, edge);
            let words = &s.capture.find;
            let (st, shown) =
                if words.is_empty() { (small, "Find a key or an action") } else { (title, words.as_str()) };
            p.text_in(b.x + 12.0, b.y + 21.0, b.w - 24.0, st, shown);
            if s.capture.finding {
                let x = b.x + 12.0 + if words.is_empty() { 0.0 } else { p.text_width(title, words) };
                p.rect(x.min(b.x + b.w - 12.0), b.y + 8.0, 1.5, 16.0, 0.0, theme::ACCENT);
            }
            hit(s, b, Target::BindFind);
            52.0
        }
        Row::Fixed(k, what) => {
            let k = if cfg!(target_os = "macos") { k.replace("Ctrl+", "\u{2318}") } else { (*k).to_owned() };
            info(p, r, title, small, what, &k)
        }
        Row::Unbind => {
            let b = Rect::new(r.x, r.y + 12.0, 170.0, 28.0);
            let down = s.pressed(Target::BindReset);
            p.outlined(b.x, b.y, b.w, b.h, 6.0, if down { theme::PRESSED } else { theme::CONTROL }, 1.0, theme::BORDER);
            theme::centred(p, b, Style::new(12.0, Weight::Semibold, theme::TEXT), "Keys as shipped");
            hit(s, b, Target::BindReset);
            52.0
        }
        Row::Rescan => button(p, s, r, Target::Rescan, "Look for new tracks"),
        Row::Updates => updates_row(p, s, r),
        Row::Service(sv) => service_row(p, s, r, *sv, (title, small)),
        Row::ModService(n) => mod_row(p, s, r, *n, (title, small)),
        Row::Opt(o) => opt_row(p, s, r, *o, (title, small), narrow),
    }
}

/// How tall a streaming service's row is.
const SERVICE_H: f32 = 74.0;
/// A service mod's row: as a service's, with a second line for what its songs come under.
const MOD_H: f32 = SERVICE_H + 17.0;

/// What a service's row says of its account.
fn account_line(s: &State, sv: crate::hub::Service) -> String {
    use crate::services::Login;
    if !crate::services::shown(sv) {
        return "Hidden: nothing of it is used or asked".into();
    }
    match (crate::services::spec(sv).login, s.hub.account_of(sv)) {
        (Login::None, _) => "No sign-in needed".into(),
        (_, Some("")) => "Signed in".into(),
        (_, Some(name)) => format!("Signed in as {name}"),
        _ if s.hub.signing_in(sv) => "Signing in on the page that opened".into(),
        (Login::Required, None) => "Not signed in: needed for it to work".into(),
        (Login::Optional, None) => "Not signed in".into(),
    }
}

/// A streaming service: its name, account and what it gives, a Sign in or Sign out button, and its Hide switch.
fn service_row(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    sv: crate::hub::Service,
    (title, small): (Style, Style),
) -> f32 {
    let n = crate::hub::Service::ALL.iter().position(|&x| x == sv).unwrap_or(0) as u8;
    let hidden = !crate::services::shown(sv);
    let sw = Rect::new(r.x + r.w - 38.0, r.y + (SERVICE_H - 22.0) * 0.5, 38.0, 22.0);
    let mut right = hide_switch(p, s, r, (sw, small), (1000 + u32::from(n), hidden), Target::ServiceHide(n));
    let signs = crate::services::spec(sv).login != crate::services::Login::None;
    if signs && !hidden && s.hub.can_sign_in_to(sv) {
        let label = if s.hub.account_of(sv).is_some() { "Sign out" } else { "Sign in" };
        right = row_button(p, s, r, right, Target::ServiceSign(n), label);
    }
    let tw = (right - r.x).max(60.0);
    let name = Style { colour: if hidden { theme::DIM } else { title.colour }, ..title };
    p.text_in(r.x, r.y + 22.0, tw, name, sv.own_label());
    p.text_in(r.x, r.y + 40.0, tw, small, &account_line(s, sv));
    p.text_in(r.x, r.y + 57.0, tw, small, &crate::services::gives_line(sv));
    p.rect(r.x, r.y + SERVICE_H - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    SERVICE_H
}

/// A row's Hide switch at `sw`, its word beside it; gives where the row's other controls must end.
fn hide_switch(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    (sw, small): (Rect, Style),
    (id, hidden): (u32, bool),
    t: Target,
) -> f32 {
    let hide_w = p.text_width(small, "Hide");
    p.text_in(sw.x - hide_w - 8.0, sw.y + 15.0, hide_w, small, "Hide");
    let on = f32::from(u8::from(hidden));
    let k = ease(s, key(K_SWITCH, id), on, on, 0.001);
    p.rect(sw.x, sw.y, sw.w, sw.h, 11.0, mix(OFF, theme::ACCENT, k));
    p.rect(sw.x + 2.0 + k * (sw.w - 22.0), sw.y + 2.0, 18.0, 18.0, 9.0, rgb(0xf2f2f7));
    hit(s, Rect::new(sw.x - hide_w - 14.0, r.y, sw.w + hide_w + 14.0, SERVICE_H), t);
    sw.x - hide_w - 20.0
}

/// A small button in a service's row, ending at `right`; gives where the next must end.
fn row_button(p: &mut Painter, s: &mut State, r: Rect, right: f32, t: Target, label: &str) -> f32 {
    let b = Rect::new(right - 84.0, r.y + (SERVICE_H - 28.0) * 0.5, 84.0, 28.0);
    let fill = if s.lit(t) { theme::PRESSED } else { theme::CONTROL };
    p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, theme::BORDER);
    theme::centred(p, b, Style::new(12.0, Weight::Semibold, theme::TEXT), label);
    hit(s, b, t);
    b.x - 10.0
}

/// An installed service mod: its name, maker and version, its key's state, and Enter key, Remove and Hide.
fn mod_row(p: &mut Painter, s: &mut State, r: Rect, n: u8, (title, small): (Style, Style)) -> f32 {
    use crate::mods::service::Login;
    let Some(m) = crate::mods::service::installed().get(usize::from(n)).cloned() else { return MOD_H };
    let hidden = !crate::services::key_shown(&m.key());
    let sw = Rect::new(r.x + r.w - 38.0, r.y + (SERVICE_H - 22.0) * 0.5, 38.0, 22.0);
    let mut right = hide_switch(p, s, r, (sw, small), (1100 + u32::from(n), hidden), Target::ModHide(n));
    right = row_button(p, s, r, right, Target::ModRemove(n), "Remove");
    let account = match (&m.login, hidden) {
        (_, true) => "Hidden: nothing of it is used or asked".to_owned(),
        (Login::None, _) => "No sign-in needed".to_owned(),
        (Login::Key { label, .. }, _) => {
            let set = if m.user_key().is_empty() { "Enter key" } else { "Change key" };
            right = row_button(p, s, r, right, Target::ModKey(n), set);
            let what = if label.is_empty() { "key" } else { label.as_str() };
            if m.user_key().is_empty() {
                format!("Needs its {what}: Enter key says where it is free")
            } else {
                format!("{what} kept")
            }
        }
    };
    let tw = (right - r.x).max(60.0);
    let name = Style { colour: if hidden { theme::DIM } else { title.colour }, ..title };
    p.text_in(r.x, r.y + 22.0, tw, name, &format!("{}  ·  mod {} by {}", m.name, m.version, m.author));
    p.text_in(r.x, r.y + 40.0, tw, small, &account);
    let gives = crate::services::gives_words(m.gives, &m.terms);
    // Under the buttons the description has the row's whole width.
    let (first, rest) = two_lines(&gives, |t| p.text_width(small, t) <= r.w);
    p.text_in(r.x, r.y + 57.0, r.w, small, first);
    p.text_in(r.x, r.y + 74.0, r.w, small, rest);
    p.rect(r.x, r.y + MOD_H - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    MOD_H
}

/// `text` cut after the most whole words that `fits` one line, and what is left for the next.
fn two_lines(text: &str, fits: impl Fn(&str) -> bool) -> (&str, &str) {
    let ends = text.match_indices(' ').map(|(at, _)| at).chain([text.len()]);
    let at = ends.take_while(|&at| fits(&text[..at])).last().unwrap_or(text.len());
    (&text[..at], text[at..].trim_start())
}

/// A setting: its title and what it does, the control on the right, or under them the row's whole width where
/// the screen is `narrow` and the control is more than a switch.
fn opt_row(p: &mut Painter, s: &mut State, r: Rect, o: Opt, (title, small): (Style, Style), narrow: bool) -> f32 {
    let mark = p.mark();
    let h = opt_row_inner(p, s, r, o, (title, small), narrow);
    // A setting another one turns off stays in its place, faded.
    if s.settings.greyed(o) {
        p.fade_since(mark, (0.0, 0.0), 0.4);
    }
    h
}

fn opt_row_inner(p: &mut Painter, s: &mut State, r: Rect, o: Opt, (title, small): (Style, Style), narrow: bool) -> f32 {
    let spec = settings::spec(o);
    let (cw, tw, stacked) = opt_room(p, o, r.w, narrow);
    let more = (note_lines(p, small, tw, spec.detail) - 1) as f32 * NOTE_LINE;
    let h = if stacked { STACKED } else { 52.0 } + more;
    let v = s.settings.get(o);
    p.text_in(r.x, r.y + 20.0, tw, title, spec.title);
    note(p, (r.x, r.y + 37.0), tw, small, spec.detail);
    let c = if stacked {
        Rect::new(r.x, r.y + 48.0 + more, cw, 32.0)
    } else {
        Rect::new(r.x + r.w - cw, r.y + (h - 26.0) * 0.5, cw, 26.0)
    };
    match spec.kind {
        Kind::Switch => {
            let sw = Rect::new(c.x, c.y + 2.0, 38.0, 22.0);
            let on = f32::from(u8::from(v != 0));
            let k = ease(s, key(K_SWITCH, o as u32), on, on, 0.001);
            p.rect(sw.x, sw.y, sw.w, sw.h, 11.0, mix(OFF, theme::ACCENT, k));
            let kx = sw.x + 2.0 + k * (sw.w - 22.0);
            p.rect(kx, sw.y + 2.0, 18.0, 18.0, 9.0, rgb(0xf2f2f7));
            // The whole row flips it, as a phone's settings do.
            hit(s, Rect::new(r.x, r.y, r.w, h), Target::Pref(o));
        }
        Kind::Segmented(names) => {
            p.outlined(c.x, c.y, c.w, c.h, 6.0, theme::CONTROL, 1.0, theme::BORDER);
            // Stacked, the choices share the width evenly; beside the name, each is as wide as its word.
            let even = c.w / names.len() as f32;
            let width =
                |p: &Painter, n: &str| if stacked { even } else { (p.text_width(small, n) + 24.0).min(even * 1.6) };
            let (mut x, mut pick) = (c.x, (0.0, 0.0));
            for (i, n) in names.iter().enumerate() {
                let bw = width(&*p, n);
                if usize::from(v) == i {
                    pick = (x - c.x, bw);
                }
                x += bw;
            }
            // The picked choice's mark slides to it, as wide as it is.
            let px = ease(s, key(K_PICK, o as u32 * 2), pick.0, pick.0, 0.3);
            let pw = ease(s, key(K_PICK, o as u32 * 2 + 1), pick.1, pick.1, 0.3);
            if pw > 4.0 {
                p.rect(c.x + px + 2.0, c.y + 2.0, pw - 4.0, c.h - 4.0, 4.0, HOVER);
            }
            let mut x = c.x;
            for (i, n) in names.iter().enumerate() {
                let bw = width(&*p, n);
                let b = Rect::new(x, c.y, bw, c.h);
                let on = usize::from(v) == i;
                let st = Style::new(
                    12.0,
                    if on { Weight::Semibold } else { Weight::Regular },
                    if on { theme::TEXT } else { theme::DIM },
                );
                if p.text_width(st, n) > b.w - 6.0 {
                    p.text_in(b.x + 4.0, b.y + b.h * 0.5 + 4.0, b.w - 8.0, st, n);
                } else {
                    theme::centred(p, b, st, n);
                }
                hit(s, b, Target::PrefPick(o, i as u8));
                x += bw;
            }
        }
        Kind::Menu(names) => {
            let open = s.pref_menu.is_some_and(|m| m.0 == o);
            p.outlined(c.x, c.y, c.w, c.h, 6.0, theme::WELL, 1.0, if open { theme::ACCENT } else { theme::BORDER });
            let now = names.get(usize::from(v)).copied().unwrap_or("");
            p.text_in(
                c.x + 10.0,
                c.y + c.h * 0.5 + 4.0,
                c.w - 30.0,
                Style::new(12.5, Weight::Regular, theme::TEXT),
                now,
            );
            // A chevron, turning up while the menu is open.
            let up = f32::from(u8::from(open));
            let k = 2.0 - 4.0 * ease(s, key(K_MENU, o as u32), up, up, 0.001);
            let (ex, ey) = (c.x + c.w - 14.0, c.y + c.h * 0.5);
            p.line((ex - 4.0, ey - k), (ex, ey + k), 1.5, theme::DIM);
            p.line((ex, ey + k), (ex + 4.0, ey - k), 1.5, theme::DIM);
            hit(s, c, Target::Pref(o));
        }
    }
    p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    h
}

/// The top bar's menus, opened from the decks with Settings shut: the waveforms' look, the microphone and the
/// main output are the same menus as on their pages.
pub fn bar_menus(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if s.prefs.is_none() {
        choices(p, s, w, h);
    }
}

/// A setting's choices, opened under its field.
fn choices(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    page_menu(p, s, w, h);
    // A menu just shut stays a moment, fading out, with nothing in it to tap.
    if s.pref_menu.is_some() || s.prefs.is_none() {
        s.pref_menu_was = s.pref_menu;
    }
    let Some((o, x, y)) = s.pref_menu_was else { return };
    let open = s.pref_menu.is_some();
    let shown = ease(s, key(K_DROP, o as u32), 0.0, if open { 1.0 } else { 0.0 }, 0.001);
    if !open && shown <= 0.01 {
        s.pref_menu_was = None;
        return;
    }
    let Kind::Menu(names) = settings::spec(o).kind else { return };
    p.layer();
    let hits = s.hits.len();
    hit(s, Rect::new(0.0, 0.0, w, h), Target::PrefsClose);
    let now = usize::from(s.settings.get(o));
    // Only the drivers running here and the buffer sizes the main output takes are offered (the one picked stays, to be seen).
    let takes = |i: usize| {
        (o != settings::Opt::Driver || i == now || djsugar_engine::driver_present(i))
            && (o != settings::Opt::Buffer
                || i == now
                || match (settings::BUFFERS.get(i).copied().flatten(), s.buffer_range) {
                    (Some(n), Some((lo, hi))) => (lo..=hi).contains(&n),
                    _ => true,
                })
    };
    let lines: Vec<Line> = names
        .iter()
        .enumerate()
        .filter(|&(i, _)| takes(i))
        .map(|(i, n)| Line::item(*n, Target::PrefPick(o, i as u8)).mark(Mark::Check(i == now)))
        .collect();
    // The choices drop open from their field on a pane of glass, fading in.
    let at = p.mark();
    theme::menu_in(p, s, (x, y + (shown - 1.0) * 10.0), Rect::new(0.0, 0.0, w, h), &lines, true, shown);
    p.fade_since(at, (0.0, 0.0), shown);
    if !open {
        s.hits.truncate(hits);
    }
}

/// A bank of eight pads in a row, each with its sound's name; a tap picks the pad's sound.
fn pads_row(p: &mut Painter, s: &mut State, r: Rect, small: Style, d: usize, bank: usize) -> f32 {
    let h = 58.0;
    let label = Style::new(12.0, Weight::Semibold, theme::DIM);
    p.text(r.x, r.y + 33.0, label, ["A", "B", "C", "D"][bank % 4]);
    let (x0, gap) = (r.x + 22.0, 6.0);
    let cw = ((r.w - 22.0 - 7.0 * gap) / 8.0).max(10.0);
    for i in 0..8 {
        let slot = bank * 8 + i;
        let b = Rect::new(x0 + i as f32 * (cw + gap), r.y + 8.0, cw, h - 16.0);
        let t = Target::PrefPad(d as u8, slot as u8);
        let fill = if s.pressed(t) { theme::PRESSED } else { theme::CONTROL };
        p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, theme::BORDER);
        let name = crate::state::sample_name(s, s.pads[d % 2][slot]);
        p.text(b.x + 6.0, b.y + 14.0, Style::new(10.0, Weight::Semibold, theme::DIM), &(i + 1).to_string());
        p.text_in(b.x + 6.0, b.y + b.h - 8.0, b.w - 10.0, small, if name.is_empty() { "-" } else { &name });
        hit(s, b, t);
    }
    h
}

/// A field showing what is picked, with a mark that it opens a menu.
pub(crate) fn dropdown(p: &mut Painter, s: &mut State, b: Rect, st: Style, text: &str, t: Target) {
    dropdown_inked(p, s, b, st, text, t, None);
}

/// A [`dropdown`], with a skin's colours before its words when given.
fn dropdown_inked(p: &mut Painter, s: &mut State, b: Rect, st: Style, text: &str, t: Target, inks: Option<[u32; 5]>) {
    let open = match t {
        Target::MixMenu(o) => s.mix_menu == Some(o),
        _ => s.page_menu.is_some_and(|m| m.0 == menu_of(t)),
    };
    let fill = if s.pressed(t) { theme::PRESSED } else { theme::CONTROL };
    p.outlined(b.x, b.y, b.w, b.h, 6.0, fill, 1.0, if open { theme::ACCENT } else { theme::BORDER });
    let tx = match inks {
        Some(inks) => b.x + 20.0 + theme::inks_strip(p, (b.x + 10.0, b.y + b.h / 2.0 - 6.0), 12.0, &inks),
        None => b.x + 9.0,
    };
    p.text_in(tx, b.y + b.h / 2.0 + 4.5, b.x + b.w - 21.0 - tx, st, text);
    let (cx, cy) = (b.x + b.w - 13.0, b.y + b.h / 2.0);
    p.line((cx - 4.0, cy - 2.0), (cx, cy + 2.0), 1.4, theme::DIM);
    p.line((cx, cy + 2.0), (cx + 4.0, cy - 2.0), 1.4, theme::DIM);
    hit(s, b, t);
}

/// A row naming a device, tapped for the menu of others.
fn picker(p: &mut Painter, s: &mut State, r: Rect, title: Style, label: &str, device: &str, t: Target) -> f32 {
    let w = (r.w * 0.55).min(300.0);
    p.text_in(r.x, r.y + 27.0, r.w - w - 12.0, title, label);
    dropdown(p, s, Rect::new(r.x + r.w - w, r.y + 8.0, w, 28.0), title, device, t);
    p.rect(r.x, r.y + 43.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    44.0
}

fn menu_of(t: Target) -> PageMenu {
    match t {
        Target::RouteDevice(i) => PageMenu::Device(i),
        Target::RouteRole(i) => PageMenu::Role(i),
        Target::RouteChannels(i) => PageMenu::Channels(i),
        Target::ClockPick => PageMenu::Clock,
        Target::CountryPick => PageMenu::Country(None),
        Target::CtlMenu(i) => PageMenu::Mapping(i),
        Target::SkinPick(part) => PageMenu::Skin(part),
        _ => PageMenu::Mic,
    }
}

/// The Sound page's open menu: an output's devices, what it may play (taking one another output plays swaps
/// the two), or the microphones.
fn page_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some((m, x, y)) = s.page_menu else { return };
    let pick = |n: usize| Target::MenuPick(n as u8);
    let lines: Vec<Line> = match m {
        PageMenu::Device(i) => {
            let now = s.outs.get(usize::from(i)).map(|o| o.device.clone()).unwrap_or_default();
            let names = s.outputs.clone().unwrap_or_default();
            std::iter::once(("The system's output".to_owned(), now.is_empty()))
                .chain(names.into_iter().map(|n| {
                    let on = n == now;
                    (n, on)
                }))
                .take(250)
                .enumerate()
                .map(|(k, (n, on))| Line::item(n, pick(k)).mark(Mark::Check(on)))
                .collect()
        }
        PageMenu::Role(i) => {
            let now = s.outs.get(usize::from(i)).map(|o| o.role);
            djsugar_engine::Role::ALL
                .into_iter()
                .enumerate()
                .map(|(k, r)| {
                    let other = s.outs.iter().enumerate().find(|(j, o)| *j != usize::from(i) && o.role == r);
                    let line = Line::item(role_label(r), pick(k)).mark(Mark::Check(Some(r) == now));
                    let swaps = !crate::state::shared_role(r) || i == 0;
                    match other {
                        Some(_) if swaps => line.hint("swaps"),
                        _ => line,
                    }
                })
                .collect()
        }
        PageMenu::Channels(i) => {
            let now = s.outs.get(usize::from(i)).map_or(0, |o| o.pair);
            // A device not known offers four pairs: an interface plugged in later may have them.
            let pairs = if s.out_channels == 0 { 4 } else { (s.out_channels / 2).max(1) };
            (0..pairs.min(32))
                .map(|k| Line::item(pair_label(k), pick(usize::from(k))).mark(Mark::Check(k == now)))
                .collect()
        }
        PageMenu::Clock => {
            let now = crate::settings::clock_output();
            std::iter::once(
                Line::item("Automatic: the first wired main output", pick(0)).mark(Mark::Check(now.is_none())),
            )
            .chain(crate::state::clock_choices(&s.outs).into_iter().enumerate().map(|(k, d)| {
                let on = now.as_deref() == Some(d.as_str());
                Line::item(device_label(&d).to_owned(), pick(k + 1)).mark(Mark::Check(on))
            }))
            .collect()
        }
        PageMenu::Mapping(_) => s
            .ctl_menu
            .iter()
            .enumerate()
            .map(|(k, (name, _, on, hint))| Line::item(name.clone(), pick(k)).mark(Mark::Check(*on)).hint(*hint))
            .collect(),
        PageMenu::Country(None) => {
            let now = crate::flow::audience::chosen_country();
            let auto = format!("Auto ({})", crate::flow::audience::device_country().to_uppercase());
            std::iter::once(Line::item(auto, pick(0)).mark(Mark::Check(now.is_none())))
                .chain(
                    crate::state::country_letters()
                        .into_iter()
                        .enumerate()
                        .map(|(k, c)| Line::item(c.to_string(), pick(k + 1))),
                )
                .collect()
        }
        PageMenu::Country(Some(l)) => {
            let now = crate::flow::audience::chosen_country();
            crate::state::countries_at(l)
                .into_iter()
                .take(250)
                .enumerate()
                .map(|(k, (code, name))| {
                    Line::item(name, pick(k)).mark(Mark::Check(now.as_deref() == Some(code.as_str())))
                })
                .collect()
        }
        PageMenu::Skin(part) => {
            let part = usize::from(part.min(1));
            let now = &s.skins.worn(crate::skin::Part::BOTH[part]).id;
            s.skins.listed[part]
                .iter()
                .take(250)
                .enumerate()
                .map(|(k, l)| {
                    let tag = match (&l.broken, &l.path) {
                        (Some(_), _) => "Does not read",
                        (None, Some(_)) => "Imported",
                        (None, None) => "Built in",
                    };
                    let mark = if l.id == *now { Mark::Check(true) } else { Mark::Inks(l.swatch) };
                    Line::item(l.name.clone(), pick(k)).mark(mark).hint(tag).enabled(l.broken.is_none())
                })
                .collect()
        }
        PageMenu::Mic => {
            let now = crate::settings::mic_device();
            let names: Vec<String> = djsugar_engine::input_devices().into_iter().map(|d| d.name).collect();
            let mut lines = vec![
                Line::item("Off", pick(0)).mark(Mark::Check(now.is_none())),
                Line::item("The system's", pick(1)).mark(Mark::Check(now.as_deref() == Some(""))),
            ];
            lines.extend(names.into_iter().take(250).enumerate().map(|(k, n)| {
                let on = now.as_deref() == Some(n.as_str());
                Line::item(n, pick(k + 2)).mark(Mark::Check(on))
            }));
            lines
        }
    };
    p.layer();
    hit(s, Rect::new(0.0, 0.0, w, h), Target::PrefsClose);
    theme::menu_in(p, s, (x, y), Rect::new(0.0, 0.0, w, h), &lines, true, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painter() -> Painter {
        Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")))
    }

    #[test]
    fn a_long_description_breaks_between_words_onto_a_second_line() {
        let fits = |t: &str| t.len() <= 12;
        assert_eq!(two_lines("Search, Audio. CC BY 3.0", fits), ("Search,", "Audio. CC BY 3.0"));
        assert_eq!(two_lines("Search", fits), ("Search", ""));
    }

    #[test]
    fn the_name_window_opened_from_settings_is_over_them_and_hit_first() {
        for (w, h, scale) in [(1920.0, 1080.0, 1.0), (1080.0 / 1.18, 2316.0 / 1.18, 1.18)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            let mut p = painter();
            s.prefs = Some(0);
            s.naming = Some(crate::state::Shelf::Tracks);
            s.naming_lastfm = true;
            p.begin(scale);
            crate::sugar::paint(&mut p, &mut s, w, h);
            let done =
                s.hits.iter().rev().find(|h| h.target == Target::NameDone(true)).expect("the window is drawn").rect;
            let (x, y) = (done.x + done.w * 0.5, done.y + done.h * 0.5);
            let top = s
                .hits
                .iter()
                .rev()
                .find(|h| (h.rect.x..h.rect.x + h.rect.w).contains(&x) && (h.rect.y..h.rect.y + h.rect.h).contains(&y))
                .map(|h| h.target);
            assert_eq!(top, Some(Target::NameDone(true)), "{w}x{h}: something is over the name window");
        }
    }

    #[test]
    fn a_settings_note_wider_than_its_row_goes_on_under_itself() {
        let p = painter();
        let o = Opt::LowLatency;
        // An upright phone's settings card leaves the note about 580 points beside its switch.
        let (_, tw, _) = opt_room(&p, o, 640.0, true);
        let text = settings::spec(o).detail;
        assert!(p.text_width(small_style(), text) > tw, "the note is meant to be longer than its line");
        let lines = note_lines(&p, small_style(), tw, text);
        assert!(lines > 1, "the note keeps to one line and is cut short");
        assert_eq!(row_h(&p, &Row::Opt(o), true, 640.0), 52.0 + (lines - 1) as f32 * NOTE_LINE);
        let (mut rest, mut n) = (text, 0);
        while !rest.is_empty() && n < lines {
            let cut = note_line(&p, small_style(), tw, rest);
            assert!(p.text_width(small_style(), &rest[..cut]) <= tw || n + 1 == NOTE_LINES, "line {n} overruns");
            rest = rest[cut..].trim_start();
            n += 1;
        }
        assert!(rest.is_empty(), "words are lost past the last line: {rest:?}");
        let short = settings::spec(Opt::SampleRate).detail;
        assert_eq!(note_lines(&p, small_style(), tw, short), 1);
        assert_eq!(note_line(&p, small_style(), 1.0, "Word"), 1, "a word wider than the line still moves on");
    }

    fn skins_in(test: &str) -> (State, std::path::PathBuf) {
        let root = crate::skin::store::tests::folder_for(&format!("appearance-{test}"));
        let dir = root.join("skins/dj");
        std::fs::create_dir_all(&dir).unwrap();
        let skin = crate::mods::zip::write(&[("skin.txt", b"name = Aqua\n[dj]\naccent = #00ffee".as_slice())]);
        std::fs::write(dir.join("aqua.djsskin"), skin).unwrap();
        let mut s = State::new(None, |_| None, None, 48_000);
        s.skins = crate::skin::store::Skins::load(Some(root.clone()), false);
        s.skins.look_again();
        (s, root)
    }

    fn appearance(s: &mut State) {
        let mut p = painter();
        s.prefs = Some(7);
        for _ in 0..3 {
            s.tick();
            p.begin(1.0);
            crate::sugar::paint(&mut p, s, 1366.0, 768.0);
        }
    }

    #[test]
    fn the_skin_menu_lists_the_built_ins_then_the_imported_ones() {
        let (s, root) = skins_in("menu");
        let dj: Vec<(&str, bool)> = s.skins.listed[0].iter().map(|l| (l.name.as_str(), l.path.is_some())).collect();
        assert_eq!(dj, [("Default", false), ("True OLED", false), ("Sugar Donut", false), ("Aqua", true)]);
        assert_eq!(s.skins.listed[0][3].swatch[2], 0x00ffee, "the strip shows the skin's own accent");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_skin_chosen_from_the_menu_is_worn_and_kept_for_the_next_launch() {
        let (mut s, root) = skins_in("pick");
        appearance(&mut s);
        s.press(Target::SkinPick(0), 0.0, 0.0);
        assert_eq!(s.page_menu.map(|m| m.0), Some(PageMenu::Skin(0)));
        let n = s.skins.listed[0].iter().position(|l| l.id == "aqua.djsskin").unwrap();
        s.press(Target::MenuPick(n as u8), 0.0, 0.0);
        assert_eq!(s.skins.dj.id, "aqua.djsskin");
        for _ in 0..300 {
            s.skins.drawn();
        }
        assert_eq!(s.skins.player.id, "default", "the player keeps its own skin");
        let again = crate::skin::store::Skins::load(Some(root.clone()), false);
        assert_eq!(again.dj.id, "aqua.djsskin");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_is_offered_only_for_an_imported_skin_and_asks_first() {
        let (mut s, root) = skins_in("delete");
        appearance(&mut s);
        assert!(s.rect_of(Target::SkinDelete(0)).is_none(), "a built-in skin cannot be deleted");
        assert!(s.rect_of(Target::SkinsMore).is_some() && s.rect_of(Target::SkinImport).is_some());
        s.skins.wear(crate::skin::Part::Dj, "aqua.djsskin").unwrap();
        appearance(&mut s);
        assert!(s.rect_of(Target::SkinDelete(0)).is_some());
        s.press(Target::SkinDelete(0), 0.0, 0.0);
        assert_eq!(s.skins.dj.id, "aqua.djsskin", "the first tap only asks");
        s.press(Target::SkinDelete(0), 0.0, 0.0);
        assert_eq!(s.skins.dj.id, "default");
        assert!(!root.join("skins/dj/aqua.djsskin").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn get_more_skins_opens_the_extra_tab_on_its_skins() {
        let (mut s, root) = skins_in("more");
        appearance(&mut s);
        s.press(Target::SkinsMore, 0.0, 0.0);
        assert!(s.prefs.is_none());
        assert_eq!(s.view, View::Extra);
        let _ = std::fs::remove_dir_all(&root);
    }
}
