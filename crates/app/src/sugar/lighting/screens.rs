//! The venue's screens on the lighting stage: each drawn as what it is, its live picture on its face, in the 3D
//! room and on the plan from above. The rig runs on a thread of its own at each screen's rate.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use djsugar_light::stage::Camera;
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use crate::state::State;
use crate::video::out::rig::{self, Cue, Rig};
use crate::video::out::screen::{Kind, Screen};
use crate::video::out::{Feel, Frame, comp, display, qr};

type V = [f32; 3];

/// What the stage hands the rig's thread each frame: the music read, and the music video as pixels.
#[derive(Debug, Default)]
struct Given {
    feel: Feel,
    video: Frame,
    has_video: bool,
}

#[derive(Debug, Default)]
struct Shared {
    rig: Mutex<Rig>,
    given: Mutex<Given>,
    running: std::sync::atomic::AtomicBool,
}

static SHARED: LazyLock<Arc<Shared>> = LazyLock::new(|| Arc::new(Shared::default()));

/// Runs `f` on the rig.
pub fn with<R>(f: impl FnOnce(&mut Rig) -> R) -> R {
    let mut r = SHARED.rig.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut r)
}

/// Adds a screen of `kind` to the stage, and starts the rig when it is the first.
pub fn add(kind: Kind) -> usize {
    let n = with(|r| {
        let name = format!("{} {}", kind.name(), r.screens.iter().filter(|s| s.kind == kind).count() + 1);
        r.add(Screen::new(kind, &name));
        r.screens.len() - 1
    });
    start();
    n
}

fn start() {
    use std::sync::atomic::Ordering;
    if SHARED.running.swap(true, Ordering::AcqRel) {
        return;
    }
    let s = SHARED.clone();
    let born = Instant::now();
    let spawned = std::thread::Builder::new().name("screens".into()).spawn(move || {
        let mut feel = Feel::default();
        let mut video = Frame::default();
        let mut clips = Clips::default();
        loop {
            let has = {
                let g = s.given.lock().unwrap_or_else(|e| e.into_inner());
                feel.clone_from(&g.feel);
                if g.has_video {
                    video.fit(g.video.w, g.video.h);
                    video.px.copy_from_slice(&g.video.px);
                }
                g.has_video
            };
            feel.time = born.elapsed().as_secs_f32();
            let wait = {
                let mut r = s.rig.lock().unwrap_or_else(|e| e.into_inner());
                if r.screens.is_empty() {
                    Duration::from_millis(250)
                } else {
                    (r.display_most, r.slow) = display::budget(djsugar_engine::background::heat());
                    clips.step(&r.program, &feel);
                    let inputs: Vec<Option<&Frame>> = r
                        .program
                        .layers
                        .iter()
                        .map(|l| match &l.source {
                            comp::Source::Music => has.then_some(&video),
                            comp::Source::Clip { path, .. } => clips.frame(path),
                            _ => None,
                        })
                        .collect();
                    r.tick(Instant::now(), &feel, &inputs);
                    rig::next_due(&r)
                }
            };
            display::step();
            std::thread::sleep(wait);
        }
    });
    if spawned.is_err() {
        SHARED.running.store(false, Ordering::Release);
    }
}

/// The clips and stills the program's layers play, each decoded on its own thread and looped.
#[derive(Debug, Default)]
struct Clips {
    open: Vec<(String, crate::video::Decoder, f64, Frame)>,
}

impl Clips {
    /// Opens clips newly in the look, lets go of those no longer in it, and moves each to where the beat says.
    fn step(&mut self, scene: &comp::Scene, f: &Feel) {
        let wanted: Vec<(&str, Option<f32>)> = scene
            .layers
            .iter()
            .filter_map(|l| match &l.source {
                comp::Source::Clip { path, beats } => Some((path.as_str(), *beats)),
                _ => None,
            })
            .collect();
        self.open.retain(|(p, ..)| wanted.iter().any(|(w, _)| w == p));
        for (path, beats) in wanted {
            if !self.open.iter().any(|(p, ..)| p == path) {
                let file = std::path::PathBuf::from(path);
                let lap = crate::video::length(&file).unwrap_or(8.0).max(0.1);
                let mut d = crate::video::Decoder::new();
                d.open_as(Some(file), path, Some(lap));
                self.open.push((path.to_owned(), d, lap, Frame::default()));
            }
            let Some((_, d, lap, pic)) = self.open.iter_mut().find(|(p, ..)| p == path) else { continue };
            let at = match beats.filter(|b| *b > 0.0 && f.music.playing) {
                Some(b) => (f.music.beat / f64::from(b)).fract() * *lap,
                None => f64::from(f.time) % *lap,
            };
            d.time((at, true, 1.0));
            if let Some(v) = d.take() {
                comp::from_nv12(&v, 640, pic);
                d.spare(Some(v));
            }
        }
    }

    fn frame(&self, path: &str) -> Option<&Frame> {
        self.open.iter().find(|(p, ..)| p == path).map(|(.., f)| f).filter(|f| f.w > 0)
    }
}

/// The song's title, artist and sung line from the loudest playing deck.
fn words(s: &State) -> (String, String, String) {
    let lead = (0..s.decks.len())
        .filter(|&d| s.telemetry.decks[d].playing && s.decks[d].volume > 0.05)
        .max_by(|&a, &b| s.decks[a].volume.total_cmp(&s.decks[b].volume));
    let Some(d) = lead else { return Default::default() };
    let Some(l) = &s.decks[d].loaded else { return Default::default() };
    let secs = s.telemetry.decks[d].position / f64::from(l.rate.max(1));
    let line = l.lyrics.current(secs).and_then(|i| l.lyrics.lines.get(i)).map(|l| l.text.clone()).unwrap_or_default();
    (l.entry.title.to_string(), l.entry.artist.to_string(), line)
}

/// Each frame on any page: the rig is handed the music, the words, the lights' blackout and the video; cheap, and
/// nothing at all with no screens placed.
pub fn frame(p: &Painter, s: &State) {
    if with(|r| r.screens.is_empty()) {
        return;
    }
    let music = s.light_music();
    display::hand_music(p.videos.iter().flatten().next());
    let mut g = SHARED.given.lock().unwrap_or_else(|e| e.into_inner());
    let (title, artist, lyric) = words(s);
    (g.feel.music, g.feel.dark) = (music, s.lights.blackout);
    g.feel.bands = Feel::bands_from_music(&music);
    (g.feel.title, g.feel.artist, g.feel.lyric) = (title, artist, lyric);
    let video = p.videos.iter().flatten().find(|v| !v.luma.is_empty());
    let Given { video: frame, has_video, .. } = &mut *g;
    *has_video = video.is_some_and(|v| comp::from_nv12(v, 320, frame));
}

/// A key for a screen's picture in the painter's store, apart from covers'.
fn key(i: usize) -> u64 {
    0x5C_4EE0_0000_0000 | i as u64
}

/// Shrinks `f` to at most a picture cell into `out`.
fn thumb(f: &Frame, out: &mut Frame) {
    let most = sugar_ui::CELL as u32;
    let k = (f.w.max(f.h) as f32 / most as f32).max(1.0);
    out.fit(((f.w as f32 / k) as u32).max(1), ((f.h as f32 / k) as u32).max(1));
    for y in 0..out.h {
        for x in 0..out.w {
            let c = f.sample((x as f32 + 0.5) / out.w as f32, (y as f32 + 0.5) / out.h as f32);
            out.set(x, y, c);
        }
    }
}

fn shade([r, g, b, _]: [u8; 4]) -> u32 {
    rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
}

/// A convex shape cut to `r`, as a fan of triangles.
fn fill(p: &mut Painter, r: Rect, pts: &[(f32, f32)], c: u32) {
    let mut poly: Vec<(f32, f32)> = pts.to_vec();
    let edges = [(1.0, 0.0, r.x), (-1.0, 0.0, -(r.x + r.w)), (0.0, 1.0, r.y), (0.0, -1.0, -(r.y + r.h))];
    for (ex, ey, k) in edges {
        let inn = |q: (f32, f32)| q.0 * ex + q.1 * ey - k;
        let mut out = Vec::with_capacity(poly.len() + 2);
        for (n, &q) in poly.iter().enumerate() {
            let prev = poly[(n + poly.len() - 1) % poly.len()];
            let (a, b) = (inn(prev), inn(q));
            if (a >= 0.0) != (b >= 0.0) {
                let t = a / (a - b);
                out.push((prev.0 + (q.0 - prev.0) * t, prev.1 + (q.1 - prev.1) * t));
            }
            if b >= 0.0 {
                out.push(q);
            }
        }
        poly = out;
        if poly.len() < 3 {
            return;
        }
    }
    for n in 1..poly.len() - 1 {
        p.tri([poly[0], poly[n], poly[n + 1]], 0.0, c);
    }
}

fn lerp(a: V, b: V, t: f32) -> V {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

/// A point on the screen's face, `u` across and `v` down from its top left.
fn on_face(c: &[V; 4], u: f32, v: f32) -> V {
    lerp(lerp(c[0], c[1], u), lerp(c[3], c[2], u), v)
}

/// The face's corners on the page, when all are in front of the eye.
fn projected(cam: &Camera, r: Rect, c: &[V; 4]) -> Option<[(f32, f32); 4]> {
    let at = |v: V| cam.project(v, r.w, r.h).map(|(x, y, _)| (r.x + x, r.y + y));
    Some([at(c[0])?, at(c[1])?, at(c[2])?, at(c[3])?])
}

/// The face lies square to the page, so the sharp picture can be laid as a plain rectangle.
fn square(q: &[(f32, f32); 4]) -> bool {
    let tol = ((q[1].0 - q[0].0).abs() + (q[3].1 - q[0].1).abs()) * 0.02 + 0.5;
    (q[0].1 - q[1].1).abs() < tol
        && (q[3].1 - q[2].1).abs() < tol
        && (q[0].0 - q[3].0).abs() < tol
        && (q[1].0 - q[2].0).abs() < tol
}

/// Stage pictures kept between frames, so drawing them allocates nothing once warm.
static THUMBS: LazyLock<Mutex<Vec<Frame>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Draws every screen in the 3D room `r` seen by `cam`, with what it shows now.
pub fn stage(p: &mut Painter, r: Rect, cam: &Camera, t: f32) {
    let Ok(mut rig) = SHARED.rig.try_lock() else { return };
    let mut thumbs = THUMBS.lock().unwrap_or_else(|e| e.into_inner());
    thumbs.resize_with(rig.screens.len(), Frame::default);
    let mut order: Vec<usize> = (0..rig.screens.len()).collect();
    let depth = |i: usize| cam.project(rig.screens[i].at, r.w, r.h).map_or(f32::MAX, |q| q.2);
    order.sort_by(|&a, &b| depth(b).total_cmp(&depth(a)));
    for i in order {
        if rig.take_fresh(i)
            && let Some(pic) = rig.picture(i)
        {
            thumb(pic, &mut thumbs[i]);
            let th = &thumbs[i];
            p.pictures.set(key(i), th.w as usize, th.h as usize, &th.px);
        }
        let sc = &rig.screens[i];
        let pic = (thumbs[i].w > 0 && sc.on).then_some(&thumbs[i]);
        body(p, r, cam, sc, pic, key(i), t);
    }
}

/// One screen as what it is: frame and stand, projector and throw, cabinets or LED dots, and its picture.
fn body(p: &mut Painter, r: Rect, cam: &Camera, sc: &Screen, pic: Option<&Frame>, key: u64, t: f32) {
    let c = sc.corners();
    let rim = match sc.kind {
        Kind::Tv | Kind::Booth => 0.04,
        Kind::LedWall => 0.06,
        Kind::Projector | Kind::Matrix => 0.0,
    };
    let grow = |k: usize, dx: f32, dy: f32| {
        let (s, co) = sc.turn.sin_cos();
        [c[k][0] + dx * co, c[k][1] + dy, c[k][2] - dx * s]
    };
    let outer = [grow(0, -rim, rim), grow(1, rim, rim), grow(2, rim, -rim), grow(3, -rim, -rim)];
    let Some(q) = projected(cam, r, &outer) else { return };
    let frame = match sc.kind {
        Kind::Projector => rgb(0x2a2a2e),
        Kind::Matrix => rgb(0x0b0b0d),
        _ => rgb(0x111114),
    };
    fill(p, r, &q, frame);
    if sc.kind == Kind::Tv && sc.at[1] - sc.size[1] * 0.5 > 0.3 {
        let foot = [sc.at[0], 0.0, sc.at[2]];
        let top = [sc.at[0], sc.at[1] - sc.size[1] * 0.5, sc.at[2]];
        if let (Some(a), Some(b)) = (cam.project(foot, r.w, r.h), cam.project(top, r.w, r.h)) {
            p.line((r.x + a.0, r.y + a.1), (r.x + b.0, r.y + b.1), 3.0, rgb(0x1c1c20));
        }
    }
    if sc.kind == Kind::Projector {
        let (s, co) = sc.turn.sin_cos();
        let throw = sc.size[0] * 1.6;
        let lens = [sc.at[0] + s * throw, sc.at[1] + sc.size[1] * 0.4, sc.at[2] + co * throw];
        if let Some(l) = cam.project(lens, r.w, r.h).map(|q| (r.x + q.0, r.y + q.1)) {
            let Some(face) = projected(cam, r, &c) else { return };
            let glow = pic.map_or(0x10, |f| 0x10 + (bright(f) * 0x20 as f32) as u32);
            for k in 0..4 {
                fill(p, r, &[l, face[k], face[(k + 1) % 4]], super::fade(rgb(0xffffff), glow / 3));
            }
            p.rect(l.0 - 9.0, l.1 - 5.0, 18.0, 10.0, 2.0, rgb(0x303036));
            p.disc(l.0, l.1, 2.5, rgb(0xfafafa), rgb(0x606068));
        }
    }
    let Some(face) = projected(cam, r, &c) else { return };
    let Some(f) = pic else {
        fill(p, r, &face, rgb(0x050506));
        return;
    };
    match sc.kind {
        Kind::Matrix => dots(p, r, cam, &c, sc, f),
        _ if square(&face) => {
            let (x0, y0) = (face[0].0.min(face[3].0), face[0].1.min(face[1].1));
            let (x1, y1) = (face[1].0.max(face[2].0), face[2].1.max(face[3].1));
            if !p.picture(key, x0, y0, x1 - x0, y1 - y0, 0.0, rgb(0xffffff)) {
                mesh(p, r, cam, &c, f, 24);
            }
        }
        _ => mesh(p, r, cam, &c, f, 24),
    }
    if sc.kind == Kind::LedWall {
        cabinets(p, r, cam, &c, sc);
    }
    if !sc.on {
        let mid = cam.project(sc.at, r.w, r.h).map(|q| (r.x + q.0, r.y + q.1));
        if let Some((x, y)) = mid {
            p.text(x - 10.0, y + 4.0, super::LABEL, "OFF");
        }
    }
    let _ = t;
}

/// The picture's mean light, 0 to 1.
fn bright(f: &Frame) -> f32 {
    let step = (f.px.len() / 4 / 64).max(1);
    let (sum, n) =
        f.px.as_chunks::<4>().0.iter().step_by(step).fold((0u32, 0u32), |(s, n), p| (s + u32::from(p[1]), n + 1));
    sum as f32 / n.max(1) as f32 / 255.0
}

/// The picture laid over a turned face as a grid of `across` cells, each its own colour, so it keeps perspective.
fn mesh(p: &mut Painter, r: Rect, cam: &Camera, c: &[V; 4], f: &Frame, across: u32) {
    let down = (across * f.h / f.w.max(1)).clamp(2, 32);
    let at = |u: f32, v: f32| cam.project(on_face(c, u, v), r.w, r.h).map(|q| (r.x + q.0, r.y + q.1));
    for j in 0..down {
        for i in 0..across {
            let (u0, u1) = (i as f32 / across as f32, (i + 1) as f32 / across as f32);
            let (v0, v1) = (j as f32 / down as f32, (j + 1) as f32 / down as f32);
            let col = shade(f.sample((u0 + u1) * 0.5, (v0 + v1) * 0.5));
            if let (Some(a), Some(b), Some(d), Some(e)) = (at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)) {
                fill(p, r, &[a, b, d, e], col);
            }
        }
    }
}

/// A pixel matrix as its LEDs: a dot each, lit the colour it shows.
fn dots(p: &mut Painter, r: Rect, cam: &Camera, c: &[V; 4], sc: &Screen, f: &Frame) {
    let (w, h) = (f.w.min(64), f.h.min(32));
    let pitch = sc.size[0] / w as f32;
    for y in 0..h {
        for x in 0..w {
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let Some(q) = cam.project(on_face(c, u, v), r.w, r.h) else { continue };
            let rad = (pitch * 0.35 / q.2 * r.h / (2.0 * (cam.fov / 2.0).tan())).max(0.6);
            let col = f.sample(u, v);
            p.disc(r.x + q.0, r.y + q.1, rad, shade(col), shade(col.map(|k| k / 2)));
        }
    }
}

/// An LED wall's cabinet seams, half a metre apart.
fn cabinets(p: &mut Painter, r: Rect, cam: &Camera, c: &[V; 4], sc: &Screen) {
    let seam = super::fade(rgb(0x000000), 0x60);
    let line = |p: &mut Painter, a: V, b: V| {
        if let (Some(a), Some(b)) = (cam.project(a, r.w, r.h), cam.project(b, r.w, r.h)) {
            p.line((r.x + a.0, r.y + a.1), (r.x + b.0, r.y + b.1), 1.0, seam);
        }
    };
    let (nx, ny) = ((sc.size[0] / 0.5).round() as u32, (sc.size[1] / 0.5).round() as u32);
    for i in 1..nx {
        let u = i as f32 / nx as f32;
        line(p, on_face(c, u, 0.0), on_face(c, u, 1.0));
    }
    for j in 1..ny {
        let v = j as f32 / ny as f32;
        line(p, on_face(c, 0.0, v), on_face(c, 1.0, v));
    }
}

/// Draws every screen on the plan from above: a bar where it stands, tinted with what it shows, and a mark for
/// its kind; `k` pixels a metre about (`ox`, `oy`), as the lights' plan lays its fixtures.
pub fn plan(p: &mut Painter, r: Rect) {
    let k = (r.w / 11.0).min(r.h / 9.0);
    let (ox, oy) = (r.x + r.w * 0.5, r.y + r.h * 0.5 - k);
    let Ok(rig) = SHARED.rig.try_lock() else { return };
    for (i, sc) in rig.screens.iter().enumerate() {
        let (s, c) = sc.turn.sin_cos();
        let hw = sc.size[0] * 0.5;
        let a = (ox + (sc.at[0] - hw * c) * k, oy + (sc.at[2] + hw * s) * k);
        let b = (ox + (sc.at[0] + hw * c) * k, oy + (sc.at[2] - hw * s) * k);
        let tint = rig.picture(i).map_or(rgb(0x3a3a40), |f| {
            let m = f.sample(0.5, 0.5);
            shade(m.map(|v| v.max(40)))
        });
        let thick = if sc.kind == Kind::Matrix { 4.0 } else { 6.0 };
        p.line(a, b, thick, tint);
        let (mx, my) = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        // Facing the crowd is toward larger z, so the mark sits in front of the bar.
        let (fx, fy) = (mx + s * 12.0, my + c * 12.0);
        match sc.kind {
            Kind::Projector => {
                let lens = (mx + s * sc.size[0] * 1.6 * k, my + c * sc.size[0] * 1.6 * k);
                p.line(lens, a, 1.0, super::fade(tint, 0x60));
                p.line(lens, b, 1.0, super::fade(tint, 0x60));
                p.rect(lens.0 - 6.0, lens.1 - 4.0, 12.0, 8.0, 2.0, rgb(0x505058));
            }
            Kind::Matrix => {
                for d in -1..=1 {
                    p.disc(fx + d as f32 * 4.0, fy, 1.5, tint, tint);
                }
            }
            Kind::LedWall => p.rect(fx - 5.0, fy - 3.0, 10.0, 6.0, 0.0, rgb(0x505058)),
            Kind::Tv | Kind::Booth => p.rect(fx - 4.0, fy - 2.0, 8.0, 4.0, 1.0, rgb(0x505058)),
        }
    }
}

/// Draws the QR code for `text` in the square at `x`, `y` of side `side`, dark on a white ground with its quiet
/// margin; false when the text is too long for one.
pub fn qr_code(p: &mut Painter, text: &str, (x, y, side): (f32, f32, f32)) -> bool {
    let Some(code) = qr::encode(text.as_bytes()) else { return false };
    let cells = code.size + 8;
    let m = side / cells as f32;
    p.rect(x, y, side, side, 4.0, rgb(0xffffff));
    for j in 0..code.size {
        for i in 0..code.size {
            if code.at(i, j) {
                p.rect(x + (i + 4) as f32 * m, y + (j + 4) as f32 * m, m + 0.3, m + 0.3, 0.0, rgb(0x000000));
            }
        }
    }
    true
}

/// A press in the screens panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Open,
    Tab(u8),
    Add(u8),
    Pick(u8),
    Remove,
    Power,
    Output(u8),
    Rate(u8),
    Pixels(u8),
    OwnLook,
    Corner(u8),
    Nudge(i8, i8),
    Bright(i8),
    Ready(u8),
    Take,
    Cut,
    Blackout,
    Master(i8),
    Layer(u8),
    AddLayer(u8),
    LayerUp,
    LayerOff,
    LayerGone,
    Blend,
    Opacity(i8),
    Visual,
    AddFx(u8),
    Fx(u8),
    FxOff,
    FxGone,
    Param(u8, i8),
    Auto,
    Save,
    Display(u8),
    Follow,
    Record,
}

/// What the panel shows: open or not, its tab, and the screen, layer and effect picked.
#[derive(Clone, Copy, Debug, Default)]
struct Ui {
    open: bool,
    tab: u8,
    screen: usize,
    layer: usize,
    fx: Option<usize>,
    corner: u8,
    /// Which effect the next add puts in.
    next_fx: usize,
}

static UI: Mutex<Ui> = Mutex::new(Ui { open: false, tab: 0, screen: 0, layer: 0, fx: None, corner: 0, next_fx: 0 });

fn ui() -> Ui {
    *UI.lock().unwrap_or_else(|e| e.into_inner())
}

const TABS: [&str; 3] = ["SCREENS", "LIVE", "EDITOR"];
const OUTPUTS: [&str; 5] = ["Stage only", "Display", "Web page", "DDP", "Art-Net"];
const RATES: [u32; 5] = [15, 25, 30, 50, 60];
const ADDS: [&str; 7] = ["+ Videos", "+ Visual", "+ Title", "+ Lyrics", "+ Clip", "+ DJ name", "+ Colour"];

/// Where clips for the screens are kept: video files put there show in the editor to add.
pub fn clips_dir() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("screens").join("clips"))
}

fn first_clip() -> Option<String> {
    let dir = clips_dir()?;
    let mut all: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    all.sort();
    all.into_iter()
        .find(|p| {
            p.extension().is_some_and(|x| ["mp4", "mov", "webm", "mkv"].iter().any(|e| x.eq_ignore_ascii_case(e)))
        })
        .map(|p| p.to_string_lossy().into_owned())
}

/// Acts on a press in the panel.
pub fn act(op: Op, dj: &str) {
    let mut u = UI.lock().unwrap_or_else(|e| e.into_inner());
    let feel = SHARED.given.lock().unwrap_or_else(|e| e.into_inner()).feel.clone();
    if let Op::Add(k) = op {
        drop(u);
        let n = add(Kind::ALL[usize::from(k) % Kind::ALL.len()]);
        UI.lock().unwrap_or_else(|e| e.into_inner()).screen = n;
        return;
    }
    with(|r| {
        let n = r.screens.len();
        let pick = u.screen.min(n.saturating_sub(1));
        match op {
            Op::Open => u.open = !u.open,
            Op::Tab(t) => u.tab = t,
            Op::Pick(i) => u.screen = usize::from(i),
            Op::Remove if n > 0 => {
                r.remove(pick);
                u.screen = pick.saturating_sub(1);
            }
            Op::Ready(i) => {
                if let Some(s) = r.looks.get(usize::from(i)).cloned() {
                    r.apply(Cue::Ready(s), &feel);
                    (u.layer, u.fx) = (0, None);
                }
            }
            Op::Take => r.apply(Cue::Take(4.0), &feel),
            Op::Cut => r.apply(Cue::Take(0.0), &feel),
            Op::Blackout => r.apply(Cue::Blackout(!r.blackout), &feel),
            Op::Master(d) => r.apply(Cue::Master(r.master + f32::from(d) * 0.1), &feel),
            Op::Follow => r.follow.on = !r.follow.on,
            Op::Record => {
                let file = recording_file().filter(|_| r.recording.is_none());
                if let Err(e) = r.record(file.as_deref()) {
                    crate::log::note(&format!("the screens' recording failed: {e}"));
                }
            }
            Op::Save => {
                if let Some(dir) = crate::video::out::look::dir() {
                    let _ = crate::video::out::look::save_in(&dir, &r.preview);
                }
                if let Some(i) = r.looks.iter().position(|s| s.name == r.preview.name) {
                    r.looks[i] = r.preview.clone();
                } else {
                    r.looks.push(r.preview.clone());
                }
            }
            _ => {}
        }
        if let Some(sc) = r.screens.get_mut(pick) {
            screen_op(op, sc, &mut u);
        }
        editor_op(op, &mut r.preview, &mut u, dj);
    });
}

fn screen_op(op: Op, sc: &mut Screen, u: &mut Ui) {
    use crate::video::out::screen::Output;
    match op {
        Op::Power => sc.on = !sc.on,
        Op::Output(k) => {
            sc.output = match k {
                1 => Output::Display(0),
                2 => Output::Web(8090),
                3 => Output::Ddp("255.255.255.255".into()),
                4 => Output::ArtNet { host: "255.255.255.255".into(), universe: 0 },
                _ => Output::None,
            }
        }
        Op::Display(n) => sc.output = Output::Display(u32::from(n)),
        Op::Rate(k) => sc.rate = RATES[usize::from(k) % RATES.len()],
        Op::Pixels(k) => sc.pixels = sizes(sc.kind)[usize::from(k) % sizes(sc.kind).len()],
        Op::OwnLook => {
            sc.own = if sc.own.is_some() { None } else { Some(crate::video::out::look::built_in()[0].clone()) }
        }
        Op::Corner(c) => u.corner = c % 4,
        Op::Nudge(dx, dy) => {
            let c = &mut sc.warp.corners[usize::from(u.corner)];
            c[0] = (c[0] + f32::from(dx) * 0.01).clamp(-0.5, 1.5);
            c[1] = (c[1] + f32::from(dy) * 0.01).clamp(-0.5, 1.5);
        }
        Op::Bright(d) => sc.brightness = (sc.brightness + f32::from(d) * 0.1).clamp(0.1, 1.0),
        _ => {}
    }
}

/// A new file for the program to be recorded to, in the screens' folder.
fn recording_file() -> Option<std::path::PathBuf> {
    let dir = crate::store::dir()?.join("screens").join("recordings");
    std::fs::create_dir_all(&dir).ok()?;
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(dir.join(format!("program-{secs}.avi")))
}

/// The picture sizes offered for a kind of screen.
fn sizes(k: Kind) -> &'static [(u32, u32)] {
    match k {
        Kind::Matrix => &[(16, 16), (32, 8), (32, 16), (32, 32), (64, 32)],
        Kind::LedWall => &[(768, 384), (1152, 576), (1536, 768), (1920, 1080)],
        _ => &[(1280, 720), (1920, 1080), (1024, 768), (3840, 2160)],
    }
}

fn editor_op(op: Op, sc: &mut comp::Scene, u: &mut Ui, dj: &str) {
    use crate::video::out::comp::{Blend, Layer, Place, Source, Words};
    use crate::video::out::fx::{Auto, Effect, Kind as Fk, Shape};
    use crate::video::out::viz::Kind as Vk;
    let li = u.layer.min(sc.layers.len().saturating_sub(1));
    match op {
        Op::Layer(i) => (u.layer, u.fx) = (usize::from(i), None),
        Op::AddLayer(k) => {
            let source = match k {
                0 => Source::Music,
                1 => Source::Visual(Vk::Spectrum),
                2 => Source::Words { what: Words::Song, place: Place::Foot, size: 0.07 },
                3 => Source::Words { what: Words::Lyric, place: Place::Middle, size: 0.12 },
                4 => match first_clip() {
                    Some(path) => Source::Clip { path, beats: Some(16.0) },
                    None => return,
                },
                5 => Source::Words {
                    what: Words::Own(if dj.is_empty() { "DJ".into() } else { dj.into() }),
                    place: Place::Top,
                    size: 0.1,
                },
                _ => Source::Colour([255, 255, 255]),
            };
            sc.layers.push(Layer::new(source));
            (u.layer, u.fx) = (sc.layers.len() - 1, None);
        }
        Op::LayerUp if li + 1 < sc.layers.len() => {
            sc.layers.swap(li, li + 1);
            u.layer = li + 1;
        }
        Op::LayerOff => {
            if let Some(l) = sc.layers.get_mut(li) {
                l.on = !l.on;
            }
        }
        Op::LayerGone if !sc.layers.is_empty() => {
            sc.layers.remove(li);
            (u.layer, u.fx) = (li.saturating_sub(1), None);
        }
        Op::Blend => {
            if let Some(l) = sc.layers.get_mut(li) {
                let at = Blend::ALL.iter().position(|b| *b == l.blend).unwrap_or(0);
                l.blend = Blend::ALL[(at + 1) % Blend::ALL.len()];
            }
        }
        Op::Opacity(d) => {
            if let Some(l) = sc.layers.get_mut(li) {
                l.opacity = (l.opacity + f32::from(d) * 0.1).clamp(0.0, 1.0);
            }
        }
        Op::Visual => {
            if let Some(Layer { source: Source::Visual(k), .. }) = sc.layers.get_mut(li) {
                let at = Vk::ALL.iter().position(|v| v == k).unwrap_or(0);
                *k = Vk::ALL[(at + 1) % Vk::ALL.len()];
            }
        }
        Op::AddFx(_) => {
            let kind = Fk::ALL[u.next_fx % Fk::ALL.len()];
            u.next_fx += 1;
            if let Some(l) = sc.layers.get_mut(li) {
                l.fx.push(Effect::new(kind));
                u.fx = Some(l.fx.len() - 1);
            }
        }
        Op::Fx(i) => u.fx = Some(usize::from(i)),
        _ => {}
    }
    let Some(e) = u.fx.and_then(|i| sc.layers.get_mut(li)?.fx.get_mut(i)) else { return };
    match op {
        Op::FxOff => e.on = !e.on,
        Op::Param(k, d) => {
            if let Some(v) = e.params.get_mut(usize::from(k)) {
                *v = (*v + f32::from(d) * 0.05).clamp(0.0, 1.0);
            }
        }
        Op::Auto => {
            let next = e.autos.first().map_or(Some(Shape::Hit), |a| {
                let at = Shape::ALL.iter().position(|s| *s == a.shape).unwrap_or(0);
                Shape::ALL.get(at + 1).copied()
            });
            e.autos.clear();
            if let Some(shape) = next {
                e.autos.push(Auto {
                    param: 0,
                    shape,
                    beats: if shape == Shape::Sine { 4.0 } else { 1.0 },
                    depth: 0.3,
                    only: None,
                });
            }
        }
        Op::FxGone => {
            if let (Some(i), Some(l)) = (u.fx, sc.layers.get_mut(li)) {
                l.fx.remove(i.min(l.fx.len() - 1));
                u.fx = None;
            }
        }
        _ => {}
    }
}

/// The screens chip on the stage, and the panel over it when open.
pub fn panel(p: &mut Painter, s: &mut State, r: Rect) {
    use super::{ACCENT, TOUCH, chip, chip_width, chips};
    let u = ui();
    let label = "SCREENS";
    let w = chip_width(p, label);
    chip(
        p,
        s,
        Rect::new(r.x + r.w - TOUCH - w - 16.0, r.y + 8.0, w, TOUCH),
        label,
        u.open,
        ACCENT,
        super::Lx::Vid(Op::Open),
    );
    if !u.open {
        return;
    }
    let area = Rect::new(r.x + 8.0, r.y + TOUCH + 16.0, r.w - 16.0, r.h - TOUCH - 24.0);
    p.rect(area.x, area.y, area.w, area.h, 12.0, super::fade(rgb(0x08080a), 0xe8));
    let x = area.x + 12.0;
    let right = area.x + area.w - 12.0;
    let tabs: Vec<(&str, bool, u32, super::Lx)> = TABS
        .iter()
        .enumerate()
        .map(|(i, t)| (*t, u.tab == i as u8, ACCENT, super::Lx::Vid(Op::Tab(i as u8))))
        .collect();
    let (_, y) = chips(p, s, x, area.y + 12.0, right, &tabs);
    let y = y + TOUCH + 12.0;
    let body = Rect::new(x, y, right - x, area.y + area.h - y - 8.0);
    match u.tab {
        0 => screens_tab(p, s, body, &u),
        1 => live_tab(p, s, body),
        _ => editor_tab(p, s, body, &u),
    }
}

type Item = (String, bool, super::Lx);

fn row(p: &mut Painter, s: &mut State, x: f32, y: f32, right: f32, items: &[Item]) -> f32 {
    let list: Vec<(&str, bool, u32, super::Lx)> =
        items.iter().map(|(t, on, op)| (t.as_str(), *on, super::ACCENT, *op)).collect();
    let (_, y) = super::chips(p, s, x, y, right, &list);
    y + super::TOUCH + 8.0
}

fn v(op: Op) -> super::Lx {
    super::Lx::Vid(op)
}

fn screens_tab(p: &mut Painter, s: &mut State, r: Rect, u: &Ui) {
    let right = r.x + r.w;
    let adds: Vec<Item> =
        Kind::ALL.iter().enumerate().map(|(i, k)| (format!("+ {}", k.name()), false, v(Op::Add(i as u8)))).collect();
    let mut y = row(p, s, r.x, r.y, right, &adds);
    let (list, picked, address): (Vec<Item>, Option<Screen>, Option<String>) = with(|rig| {
        let pick = u.screen.min(rig.screens.len().saturating_sub(1));
        let list =
            rig.screens.iter().enumerate().map(|(i, sc)| (sc.name.clone(), i == pick, v(Op::Pick(i as u8)))).collect();
        (list, rig.screens.get(pick).cloned(), rig.web_address(pick))
    });
    if list.is_empty() {
        p.text(r.x, y + 20.0, super::LABEL, "Add a screen: it stands on the stage, showing what it will show.");
        return;
    }
    y = row(p, s, r.x, y, right, &list);
    let Some(sc) = picked else { return };
    p.text_in(r.x, y + 10.0, r.w, super::LABEL, &format!("{}  {}  ->  {}", sc.kind.name(), sc.name, sc.output.name()));
    y += 22.0;
    use crate::video::out::screen::Output;
    let out_k = match sc.output {
        Output::None => 0,
        Output::Display(_) => 1,
        Output::Web(_) => 2,
        Output::Ddp(_) => 3,
        Output::ArtNet { .. } => 4,
    };
    let outs: Vec<Item> =
        OUTPUTS.iter().enumerate().map(|(i, o)| (o.to_string(), out_k == i, v(Op::Output(i as u8)))).collect();
    y = row(p, s, r.x, y, right, &outs);
    let found = display::found();
    if let Output::Display(n) = sc.output
        && !found.is_empty()
    {
        let pick = |(i, f): (usize, &display::Found)| {
            (format!("{} {}x{}", f.name, f.size.0, f.size.1), n == i as u32, v(Op::Display(i as u8)))
        };
        let list: Vec<Item> = found.iter().enumerate().map(pick).collect();
        y = row(p, s, r.x, y, right, &list);
    }
    let mut set: Vec<Item> = sizes(sc.kind)
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| (format!("{w}x{h}"), sc.pixels == (w, h), v(Op::Pixels(i as u8))))
        .collect();
    set.extend(RATES.iter().enumerate().map(|(i, &f)| (format!("{f} fps"), sc.rate == f, v(Op::Rate(i as u8)))));
    y = row(p, s, r.x, y, right, &set);
    let mut more: Vec<Item> = vec![
        (if sc.on { "On" } else { "Off" }.into(), sc.on, v(Op::Power)),
        ("Own look".into(), sc.own.is_some(), v(Op::OwnLook)),
        ("Remove".into(), false, v(Op::Remove)),
    ];
    if matches!(sc.kind, Kind::Matrix | Kind::LedWall) {
        more.push((format!("Brightness {:.0}%", sc.brightness * 100.0), false, v(Op::Bright(1))));
        more.push(("Dimmer".into(), false, v(Op::Bright(-1))));
    }
    y = row(p, s, r.x, y, right, &more);
    if sc.kind == Kind::Projector {
        let mut warp: Vec<Item> = ["Top left", "Top right", "Foot right", "Foot left"]
            .iter()
            .enumerate()
            .map(|(i, c)| (c.to_string(), u.corner == i as u8, v(Op::Corner(i as u8))))
            .collect();
        for (t, dx, dy) in [("Left", -1, 0), ("Right", 1, 0), ("Up", 0, -1), ("Down", 0, 1)] {
            warp.push((t.into(), false, v(Op::Nudge(dx, dy))));
        }
        y = row(p, s, r.x, y, right, &warp);
    }
    let note = with(|rig| rig.note(u.screen).to_owned());
    let how = match &sc.output {
        Output::Display(n) => match found.get(*n as usize) {
            Some(f) => format!("Full screen on {}", f.name),
            None => "Plug in HDMI or USB-C, or cast the screen from the system: it shows here once found.".into(),
        },
        Output::Ddp(_) => "Sends to every pixel controller on the network listening for DDP.".into(),
        Output::ArtNet { .. } => "Broadcasts Art-Net from universe 0, 170 pixels a universe.".into(),
        Output::Web(_) => {
            address.clone().map_or("Starting the page...".into(), |a| format!("Open {a} on any TV or tablet"))
        }
        _ => "Shown on the stage only.".into(),
    };
    p.text_in(r.x, y + 16.0, r.w, super::LABEL, if note.is_empty() { &how } else { &note });
    if let Some(a) = address {
        let side = (r.y + r.h - y - 30.0).min(160.0);
        if side > 60.0 {
            qr_code(p, &a, (r.x, y + 28.0, side));
        }
    }
}

fn live_tab(p: &mut Painter, s: &mut State, r: Rect) {
    let right = r.x + r.w;
    let (looks, program, preview, blackout, master, follow, recorded) = with(|rig| {
        let pv = rig.preview.name.clone();
        let looks: Vec<Item> =
            rig.looks.iter().enumerate().map(|(i, l)| (l.name.clone(), l.name == pv, v(Op::Ready(i as u8)))).collect();
        let recorded = rig.recording.as_ref().map(|r| r.frames());
        (looks, rig.program.name.clone(), pv, rig.blackout, rig.master, rig.follow.on, recorded)
    });
    p.text_in(r.x, r.y + 14.0, r.w, super::LABEL, &format!("LIVE  {program}     NEXT  {preview}"));
    let mut y = row(p, s, r.x, r.y + 26.0, right, &looks);
    let go: Vec<Item> = vec![
        ("Take (4 beats)".into(), false, v(Op::Take)),
        ("Cut".into(), false, v(Op::Cut)),
        ("Blackout".into(), blackout, v(Op::Blackout)),
        (format!("Master {:.0}%", master * 100.0), false, v(Op::Master(1))),
        ("Lower".into(), false, v(Op::Master(-1))),
        ("Follow the show".into(), follow, v(Op::Follow)),
        (recorded.map_or("Record".into(), |n| format!("Recording {}s", n / 30)), recorded.is_some(), v(Op::Record)),
    ];
    y = row(p, s, r.x, y, right, &go);
    preview_box(p, Rect::new(r.x, y, (r.w * 0.5).min(360.0), r.y + r.h - y));
}

/// The next look drawn small, as it will go out.
fn preview_box(p: &mut Painter, r: Rect) {
    if r.h < 40.0 {
        return;
    }
    let w = r.w.min(r.h * 16.0 / 9.0);
    let feel = SHARED.given.lock().unwrap_or_else(|e| e.into_inner()).feel.clone();
    let Ok(mut rig) = SHARED.rig.try_lock() else { return };
    let f = rig.draw_preview(192, &feel, &[]);
    p.pictures.set(PREVIEW, f.w as usize, f.h as usize, &f.px);
    p.picture(PREVIEW, r.x, r.y, w, w * 9.0 / 16.0, 8.0, rgb(0xffffff));
}

const PREVIEW: u64 = 0x5C_4EE0_FFFF_0000;

fn editor_tab(p: &mut Painter, s: &mut State, r: Rect, u: &Ui) {
    let right = r.x + r.w;
    let scene = with(|rig| rig.preview.clone());
    p.text_in(r.x, r.y + 14.0, r.w, super::LABEL, &format!("EDITING  {}  (the next look)", scene.name));
    let li = u.layer.min(scene.layers.len().saturating_sub(1));
    let mut layers: Vec<Item> = scene
        .layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            (format!("{}{}", l.source.name(), if l.on { "" } else { " (off)" }), i == li, v(Op::Layer(i as u8)))
        })
        .collect();
    layers.extend(ADDS.iter().enumerate().map(|(i, a)| (a.to_string(), false, v(Op::AddLayer(i as u8)))));
    let mut y = row(p, s, r.x, r.y + 26.0, right, &layers);
    let Some(l) = scene.layers.get(li) else { return };
    let mut tools: Vec<Item> = vec![
        (format!("Blend {}", l.blend.name()), false, v(Op::Blend)),
        (format!("Opacity {:.0}%", l.opacity * 100.0), false, v(Op::Opacity(1))),
        ("Fainter".into(), false, v(Op::Opacity(-1))),
        ("Up".into(), false, v(Op::LayerUp)),
        (if l.on { "Hide" } else { "Show" }.into(), false, v(Op::LayerOff)),
        ("Delete".into(), false, v(Op::LayerGone)),
    ];
    if let comp::Source::Visual(k) = l.source {
        tools.insert(0, (format!("Visual {}", k.name()), true, v(Op::Visual)));
    }
    y = row(p, s, r.x, y, right, &tools);
    let mut fx: Vec<Item> =
        l.fx.iter()
            .enumerate()
            .map(|(i, e)| (e.kind.name().to_string(), u.fx == Some(i), v(Op::Fx(i as u8))))
            .collect();
    let next = crate::video::out::fx::Kind::ALL[u.next_fx % crate::video::out::fx::Kind::ALL.len()];
    fx.push((format!("+ {}", next.name()), false, v(Op::AddFx(0))));
    fx.push(("Save look".into(), false, v(Op::Save)));
    y = row(p, s, r.x, y, right, &fx);
    if let Some(e) = u.fx.and_then(|i| l.fx.get(i)) {
        let mut set: Vec<Item> = Vec::new();
        for (k, (name, _)) in e.kind.params().iter().enumerate() {
            set.push((format!("{name} {:.0}%", e.params[k] * 100.0), false, v(Op::Param(k as u8, 1))));
            set.push(("-".into(), false, v(Op::Param(k as u8, -1))));
        }
        let auto = e.autos.first().map_or("Follow beat: off".into(), |a| format!("Follow: {}", a.shape.name()));
        set.push((auto, !e.autos.is_empty(), v(Op::Auto)));
        set.push((if e.on { "Bypass" } else { "Enable" }.into(), !e.on, v(Op::FxOff)));
        set.push(("Remove effect".into(), false, v(Op::FxGone)));
        y = row(p, s, r.x, y, right, &set);
    }
    preview_box(p, Rect::new(r.x, y, (r.w * 0.5).min(360.0), r.y + r.h - y));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_adds_a_layer_and_an_effect_and_moves_its_setting() {
        let mut scene = comp::Scene::default();
        let mut u = Ui::default();
        editor_op(Op::AddLayer(1), &mut scene, &mut u, "");
        assert_eq!(scene.layers.len(), 2);
        assert_eq!(u.layer, 1);
        editor_op(Op::AddFx(0), &mut scene, &mut u, "");
        assert_eq!(u.fx, Some(0));
        let before = scene.layers[1].fx[0].params[0];
        editor_op(Op::Param(0, 1), &mut scene, &mut u, "");
        assert!(scene.layers[1].fx[0].params[0] > before);
        editor_op(Op::Auto, &mut scene, &mut u, "");
        assert_eq!(scene.layers[1].fx[0].autos.len(), 1);
        editor_op(Op::FxGone, &mut scene, &mut u, "");
        assert!(scene.layers[1].fx.is_empty());
    }

    #[test]
    fn a_dj_name_layer_carries_the_name_given() {
        let mut scene = comp::Scene::default();
        let mut u = Ui::default();
        editor_op(Op::AddLayer(5), &mut scene, &mut u, "Sugar");
        assert_eq!(scene.layers[1].source.name(), "Sugar");
    }

    #[test]
    fn a_projector_corner_is_nudged_and_others_stay() {
        let mut sc = Screen::new(Kind::Projector, "p");
        let mut u = Ui::default();
        screen_op(Op::Corner(1), &mut sc, &mut u);
        screen_op(Op::Nudge(-1, 2), &mut sc, &mut u);
        assert!((sc.warp.corners[1][0] - 0.99).abs() < 1e-4 && (sc.warp.corners[1][1] - 0.02).abs() < 1e-4);
        assert_eq!(sc.warp.corners[0], [0.0, 0.0]);
    }

    #[test]
    fn a_face_square_to_the_eye_is_seen_as_square_and_a_turned_one_is_not() {
        assert!(square(&[(10.0, 10.0), (110.0, 10.0), (110.0, 60.0), (10.0, 60.0)]));
        assert!(!square(&[(10.0, 10.0), (110.0, 25.0), (110.0, 45.0), (10.0, 60.0)]));
    }

    #[test]
    fn a_point_half_across_and_down_the_face_is_its_middle() {
        let sc = Screen::new(Kind::Tv, "t");
        let m = on_face(&sc.corners(), 0.5, 0.5);
        assert!((0..3).all(|k| (m[k] - sc.at[k]).abs() < 1e-4));
    }

    #[test]
    fn a_wall_picture_shrinks_to_fit_one_picture_cell() {
        let mut out = Frame::default();
        thumb(&Frame::new(640, 320), &mut out);
        assert_eq!((out.w, out.h), (sugar_ui::CELL as u32, sugar_ui::CELL as u32 / 2));
    }

    #[test]
    fn a_screen_facing_the_crowd_is_seen_from_the_front_view() {
        let venue = djsugar_light::stage::Venue::template(djsugar_light::stage::Template::Stage);
        let cam = Camera::preset(&venue, djsugar_light::stage::View::Crowd);
        let sc = Screen::new(Kind::LedWall, "w");
        let r = Rect::new(0.0, 0.0, 800.0, 450.0);
        let q = projected(&cam, r, &sc.corners()).expect("in front of the eye");
        assert!(q[0].0 < q[1].0 && q[0].1 < q[3].1, "left on the left, top at the top");
    }
}
