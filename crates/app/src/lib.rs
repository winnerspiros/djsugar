mod ahead;
pub mod autoopen;
mod bridge;
mod choose;
pub mod chord;
mod classic;
mod clock;
mod controllers;
mod count;
mod create;
mod edit;
pub mod editor;
mod editor_ui;
mod emoji;
mod estimate;
mod every;
mod extra;
mod find;
mod float;
mod flow;
mod fxpads;
mod games;
mod google;
mod haptic;
mod hub;
mod interop;
pub mod keys;
mod lamps;
mod lampshow;
pub mod layout;
mod library;
/// The rig of lights and its show.
mod lights;
mod lightsong;
mod listen;
mod log;
mod lyrics;
mod media;
mod mix;
mod models;
mod mods;
mod open;
pub mod own;
mod pick;
mod plays;
mod pool;
mod prefs;
/// Song maps, chemistry and sets, for the Prepare view.
pub mod prepare;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
mod promotion;
mod readymix;
mod related;
mod related_kept;
mod seek;
mod services;
mod settings;
mod sfx;
mod short;
mod signin;
mod skin;
mod skips;
mod small_cache;
mod sounds;
mod spotify;
mod stamp;
mod state;
mod store;
/// Where saved state lives, set before the app starts.
pub use store::set_dir as set_data_dir;
mod automix;
#[cfg(test)]
mod bench;

/// Paints `s` a few frames at `w` by `h` pixels and `scale` on the software GPU, and writes it to `path` as PPM,
/// for a person to look at.
#[cfg(test)]
pub(crate) fn picture(s: &mut state::State, (w, h): (f32, f32), scale: f32, path: &str) {
    let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
    let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
    for _ in 0..3 {
        p.begin(scale);
        sugar::paint(&mut p, s, w / scale, h / scale);
    }
    let ground = p.ground();
    r.render(&mut p, ground);
    r.read(|px| {
        let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
        for row in px.bytes.chunks(px.stride).take(px.height as usize) {
            for b in row[..px.width as usize * 4].chunks(4) {
                out.extend_from_slice(&[b[2], b[1], b[0]]);
            }
        }
        let path = std::path::Path::new(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, out).unwrap();
    });
}

/// Points the cache at one folder of the system's temporary ones, so tests never fill the user's cache; a fixed
/// name, so runs reuse it rather than leave a new one each time.
#[cfg(test)]
pub(crate) fn no_test_cache() {
    djsugar_engine::cache::set_dir(std::env::temp_dir().join("djsugar-tests-cache"));
}

#[cfg(test)]
#[test]
fn tests_keep_their_cache_out_of_the_users() {
    no_test_cache();
    let dir = djsugar_engine::cache::analysis_dir().expect("a cache folder");
    assert!(dir.starts_with(std::env::temp_dir()), "{dir:?}");
}
mod sugar;
mod sugardeck;
mod theme;
mod tilt;
mod torchshow;
mod tour;
mod trial;
mod update;
mod video;
mod wrong_tidal;

use sugar_ui::{Fonts, Painter};

use state::State;
pub use state::{Key, Mods, Reader, clear_lane, send_lane};

/// What the system's bars, camera cutout and rounded corners take in from each edge, in pixels: left, top,
/// right, bottom. Set by the platform as the window changes; kept clear of when the edges are not drawn to.
static INSETS: [std::sync::atomic::AtomicU32; 4] = [const { std::sync::atomic::AtomicU32::new(0) }; 4];

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) fn set_insets(insets: [u32; 4]) {
    for (to, n) in INSETS.iter().zip(insets) {
        to.store(n, std::sync::atomic::Ordering::Relaxed);
    }
}

static FONT: &[u8] = include_bytes!("../../../res/fonts/Inter.ttf");

#[derive(Debug)]
pub struct Ui {
    /// Whether a frame was handed to the screen and [`Ui::start`] ran.
    started: bool,
    painter: Painter,
    state: Box<State>,
    /// The windows of its own Create has, and the one what comes next happens in.
    panes: Vec<own::Pane>,
    aim: Option<u32>,
    size: (f32, f32),
    scale: f32,
    /// Where the page starts in the window, in pixels: past the left and top insets when kept clear of.
    inset: (f32, f32),
    /// The window in pixels and the device's own scale, before the DJ's interface scale.
    pixels: (u32, u32),
    device: f32,
    /// How much larger than the DJ's the player is drawn: on a phone, about as its own apps are.
    pub listen_boost: f32,
    /// When the targets were last written for a test phone's script, and what was written.
    targets_at: Option<std::time::Instant>,
    targets_text: String,
    /// The window's size before the mini player shrank it.
    full: Option<(u32, u32)>,
    /// Since when frames are counted for the log, and how many.
    frames: (std::time::Instant, u32),
    /// The audio callbacks' count, sound made and time taken at the last log line.
    audio_was: [f64; 3],
    /// Time spent ticking, laying out, drawing up, sending, showing, kept to pace and waiting for a picture, since the note.
    frame_work: [std::time::Duration; 7],
    /// What the frames' drawing up went on, summed as `frame_work` is (see [`sugar_ui::Spent::drawn`]).
    drawn_work: [std::time::Duration; 5],
    /// Frames drawn, draws, passes and bytes sent to the GPU, since the note.
    gpu_sent: [u64; 4],
    /// The GPU's own time over frames, as it comes back from it.
    gpu_work: sugar_ui::GpuWork,
    /// The music's pictures' tier of light, from the GPU's time, and when it was last told that time.
    tiers: (sugar_ui::Tiers, std::time::Instant),
    /// Frames kept as shown, and drawn for a new screen, waiting pictures, a change or a video's picture, since
    /// the last note.
    frames_kept: [u32; 5],
    /// What the GPU holds by kind, in megabytes, as of the last frame drawn.
    gpu_held: [(&'static str, u64); 5],
    /// Megabytes the GPU's allocator uses and has reserved, read for the log's note.
    gpu_pool: Option<(u64, u64)>,
    /// The skin change and part the painter's inks were taken for.
    inks_for: (u64, skin::Part),
    what_changed: Option<sugar_ui::Change>,
    /// The view the last frame showed, to tell once what the first frame of a new one cost.
    view_shown: Option<crate::state::View>,
    /// When the last frame was drawn, and the longest gap between two since the last note.
    last_frame: std::time::Instant,
    slowest: std::time::Duration,
    /// The longest the screen's thread went without looking for input since the last note: a long gap between frames
    /// while nothing moves is the screen at rest, this is the app not answering.
    busiest: std::time::Duration,
    /// Tells the scheduler each frame's work and when it is due, so the clock is not let sink below what the frames
    /// need: left to judge the UI thread light, the phone ran it at its slowest speed and frames came late.
    hint: djsugar_engine::hint::Hint,
}

thread_local! {
    /// The gaps between frames since the last note, in milliseconds, for the perf line's percentiles.
    static GAPS: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The time a frame is asked to be laid out and handed to the GPU in, told to the scheduler.
const FRAME_TARGET: std::time::Duration = std::time::Duration::from_millis(2);

/// A frame taking this long is noted on its own: it is seen as the screen stopping.
const SLOW_FRAME: std::time::Duration = std::time::Duration::from_millis(100);

/// A wait this long for a picture to draw on is told with what the app holds: the system's look at the memory
/// of the app on top, a minute apart, walks every page of it under the lock a picture's taking may wait for,
/// and the log's stalls came in pairs exactly 60 s apart.
const STALLED_PICTURE: std::time::Duration = std::time::Duration::from_millis(100);

/// What the app holds in memory, from `/proc/self/status`: all of it, its own and the files' shares, and the
/// page tables a walk over it reads.
fn held_memory(status: &str) -> Option<String> {
    let kb = |key: &str| {
        status.lines().find_map(|l| {
            l.strip_prefix(key)?.strip_prefix(':')?.trim().strip_suffix(" kB")?.trim().parse::<u64>().ok()
        })
    };
    let (rss, anon, file) = (kb("VmRSS")?, kb("RssAnon")?, kb("RssFile")?);
    let tables = kb("VmPTE").map_or(String::new(), |t| format!(" in {t} kB of page tables"));
    Some(format!("{} MB ({} MB its own, {} MB of files){tables}", rss / 1024, anon / 1024, file / 1024))
}

/// The mini player's window, in points.
const MINI: (f32, f32) = (400.0, 150.0);

/// A build auto update fetched goes in as the app closes, where it is not put in while it runs.
impl Drop for Ui {
    fn drop(&mut self) {
        if self.state.quit {
            update::at_close();
        }
    }
}

impl Ui {
    pub fn new(read: Reader) -> Self {
        log::hook();
        log::blade_lines();
        // Before any other thread starts: the models share few cores, and leave the rest to the sound.
        djsugar_engine::background::configure();
        stage("ui");
        let engine = crate::bridge::Bridge::start(read);
        let out_rate = engine.rate();
        let status = None;
        let engine = Some(engine);
        stage("audio open");
        crate::models::install();
        let mut state = Box::new(State::new(engine, read, status, out_rate));
        // A test phone, whose settings cannot be reached from outside, is told to log by a system property.
        #[cfg(target_os = "android")]
        let told = android::told_to_log();
        #[cfg(not(target_os = "android"))]
        let told = false;
        let trial = trial::marked();
        log::set(state.settings.on(settings::Opt::Log) || told || trial);
        if trial {
            let scenario = trial::scenario();
            log::note(&format!("a test loop's run, scenario {scenario}: the first song found is played and timed"));
            state.trial = Some(trial::Trial::new(std::time::Instant::now(), scenario));
        }
        stage("state ready");
        Self {
            started: false,
            painter: Painter::new(Fonts::new(FONT).with_spare(spare_font)),
            state,
            panes: Vec::new(),
            aim: None,
            size: (1.0, 1.0),
            inset: (0.0, 0.0),
            scale: 1.0,
            pixels: (1, 1),
            device: 1.0,
            listen_boost: LISTEN_SCALE / UI_SCALE,
            targets_at: None,
            targets_text: String::new(),
            full: None,
            frames: (std::time::Instant::now(), 0),
            audio_was: [0.0; 3],
            frame_work: Default::default(),
            drawn_work: Default::default(),
            gpu_sent: [0; 4],
            gpu_work: Default::default(),
            tiers: (Default::default(), std::time::Instant::now()),
            frames_kept: [0; 5],
            gpu_held: [("", 0); 5],
            gpu_pool: None,
            inks_for: (0, skin::Part::Dj),
            what_changed: None,
            view_shown: None,
            last_frame: std::time::Instant::now(),
            slowest: std::time::Duration::ZERO,
            busiest: std::time::Duration::ZERO,
            hint: djsugar_engine::hint::Hint::default(),
        }
    }

    /// The size the window should take, asked once as the mini player opens and once as it closes.
    pub fn wanted_size(&mut self) -> Option<(u32, u32)> {
        if self.state.mini == self.full.is_some() {
            return None;
        }
        if self.state.mini {
            self.full = Some(self.pixels);
            return Some(((MINI.0 * self.device) as u32, (MINI.1 * self.device) as u32));
        }
        self.full.take()
    }

    /// Only the mini player is shown.
    pub fn mini(&self) -> bool {
        self.state.mini
    }

    /// Listen or Games is shown, so the window may be turned upright.
    pub fn upright_allowed(&self) -> bool {
        may_stand(&self.state)
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.pixels = (width, height);
        self.device = scale;
        self.fit();
    }

    /// The scale drawn at: the device's times the DJ's interface scale. The player is drawn as a phone's own apps
    /// are, at the density the system asks for, so long as its short side keeps room for a page.
    fn fit(&mut self) {
        let [l, t, r, b] = if self.state.settings.on(settings::Opt::Edges) {
            [0; 4]
        } else {
            INSETS.each_ref().map(|n| n.load(std::sync::atomic::Ordering::Relaxed))
        };
        let pixels = (self.pixels.0.saturating_sub(l + r).max(1), self.pixels.1.saturating_sub(t + b).max(1));
        self.inset = (l.min(self.pixels.0) as f32, t.min(self.pixels.1) as f32);
        // Only a phone's player is drawn larger; a tablet or desktop window keeps the room for its bar.
        let device = page_device(&self.state, self.device, self.listen_boost, pixels);
        let room = if cfg!(target_os = "android") { 1.0 } else { room(pixels, self.device) };
        self.scale = (device * room * self.state.settings.ui_scale()).max(0.25);
        self.size = (pixels.0 as f32 / self.scale, pixels.1 as f32 / self.scale);
    }

    /// Pixels per point as drawn now: the device's scale grown for the room a big screen has, so pixels a test
    /// presses at land where the targets are.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn animating(&self) -> bool {
        self.state.animating()
    }

    /// The least time between two frames.
    pub fn frame_gap(&self) -> std::time::Duration {
        self.state.frame_gap()
    }

    /// Whether the screen may refresh at sixty instead of its top rate, and why: while nothing moves fast, and
    /// always while the system says the device is severely hot, touch or not: flipping rates per touch only heats it.
    pub fn slow_screen(&self) -> (bool, &'static str) {
        let pace = self.state.pace();
        if pace.severe {
            return (true, "the system says the device is hot");
        }
        let (gap, why) = pace.uncapped();
        (gap >= std::time::Duration::from_millis(16), why)
    }

    /// The most frames a second the Frame rate setting lets be drawn, for the screen to be slowed to; None uncapped.
    pub fn frame_cap(&self) -> Option<u16> {
        Some(self.state.settings.frame_cap()).filter(|&c| c > 0)
    }

    /// Whether the screen is held the way it is, whichever way the phone turns.
    pub fn rotation_locked(&self) -> bool {
        self.state.settings.on(crate::settings::Opt::LockRotation)
    }

    /// What a frame does besides drawing: run while none is drawn, so the music goes on in the background.
    pub fn tick(&mut self) {
        self.state.tick();
    }

    /// What the first frame needs none of: model files, the library walk and the YouTube player script, started
    /// once it is shown so their threads do not compete with it for the cores.
    fn start(&mut self) {
        let state = &mut self.state;
        models::ready();
        state.settings.updates();
        update::start();
        // Every system fetches its accelerated parts (Beat This!, the stems, the aligner, the restorer) alike.
        if state.settings.on(settings::Opt::LyricsByEar) || state.settings.on(settings::Opt::Stems) {
            #[cfg(target_os = "android")]
            models::npu();
            #[cfg(any(windows, target_os = "linux"))]
            models::desktop();
            #[cfg(target_vendor = "apple")]
            models::apple();
        }
        // The models this device and view use load behind the first frame, so the first song and button wait on none.
        djsugar_engine::preload::ahead();
        state.scan_at_launch();
        // The YouTube player script takes seconds to load; have it ready before the first download.
        std::thread::spawn(|| sugar_net::cipher::load().ok());
    }

    pub fn render(&mut self, renderer: &mut sugar_ui::Renderer<'_>) {
        if self.pixels.0 == 0 || self.pixels.1 == 0 {
            return;
        }
        renderer.set_vsync(self.state.settings.vsync());
        if log::on() && self.frames.0.elapsed().as_secs() >= 10 {
            self.gpu_pool = renderer.gpu_pool();
        }
        self.count_frame();
        let began = std::time::Instant::now();
        self.state.tick();
        let ticked = std::time::Instant::now();
        self.fit();
        let part = if self.state.view == crate::state::View::Lib { skin::Part::Player } else { skin::Part::Dj };
        if self.inks_for != (self.state.skins.rev, part) {
            self.inks_for = (self.state.skins.rev, part);
            self.painter.inks = self.state.skins.worn(part).skin.look(part).inks(part);
        }
        self.state.skins.drawn();
        if let Some(said) = self.state.skins.said.take() {
            self.state.status = Some(said);
        }
        let (state, (w, h)) = (&mut self.state, self.size);
        self.painter.frame(self.scale, |p| sugar::paint(p, state, w, h));
        self.painter.shift(self.inset.0, self.inset.1);
        let painted = std::time::Instant::now();
        // The music's pictures are lit as richly as the GPU's own time allows, so it is asked while they show.
        let lit = self.painter.has_scene();
        renderer.timed(log::on() || lit);
        renderer.light(self.tiers.0.tier());
        // The music's pictures cost the GPU most of a frame on a hot phone: drawn smaller there, a quarter or a ninth
        // of their pixels, stretched to the page; as they are on a cool one.
        renderer.shrink_pictures(match djsugar_engine::background::heat() {
            0 | 1 => 1,
            2 => 2,
            _ => 3,
        });
        let ground = self.painter.ground();
        let spent = renderer.render(&mut self.painter, ground);
        if !self.started {
            self.started = true;
            self.start();
        }
        self.state.fresh = false;
        if let Some(w) = renderer.what_changed() {
            self.what_changed = Some(w);
        }
        if log::on() {
            self.dump_targets();
        }
        let notes = renderer.notes();
        let made = notes.len();
        for note in notes {
            log::note(&note);
        }
        let work = renderer.work();
        let view = self.state.view;
        if self.view_shown.is_some_and(|v| v != view) && log::on() {
            log::note(&format!(
                "the {view:?} view's first frame took {} ms ({} ms drawn up, {} ms writing commands): {} kB sent to the \
                 GPU, {} draws, {} bind groups and {made} pipelines made",
                began.elapsed().as_millis(),
                spent.drawn_up.as_millis(),
                spent.drawn[3].as_millis(),
                work.bytes / 1024,
                work.draws,
                work.bound
            ));
        }
        self.view_shown = Some(view);
        for (sum, n) in self.gpu_sent.iter_mut().zip([work.frames, work.draws, work.passes]) {
            *sum += u64::from(n);
        }
        self.gpu_sent[3] += work.bytes;
        for (sum, n) in self.frames_kept.iter_mut().zip(renderer.kept()) {
            *sum += n;
        }
        self.gpu_held = renderer.gpu_megabytes();
        if let Some(w) = renderer.gpu_work() {
            let (was, secs) = (self.tiers.0.tier(), self.tiers.1.elapsed().as_secs_f32());
            self.tiers.1 = std::time::Instant::now();
            let tier = if lit { self.tiers.0.heed(w.frames, w.ns.iter().sum(), secs) } else { was };
            if tier != was && log::on() {
                let ms = w.ns.iter().sum::<u64>() as f64 / f64::from(w.frames.max(1)) / 1e6;
                log::note(&format!(
                    "the music's pictures lit at {tier:?} from {was:?}: the GPU took {ms:.1} ms a frame"
                ));
            }
            self.gpu_work.frames += w.frames;
            for (sum, ns) in self.gpu_work.ns.iter_mut().zip(w.ns) {
                *sum += ns;
            }
        }
        let parts = [
            ticked - began,
            painted - ticked,
            spent.drawn_up,
            spent.sent,
            spent.presented,
            spent.paced,
            spent.acquired,
        ];
        for (sum, part) in self.frame_work.iter_mut().zip(parts) {
            *sum += part;
        }
        for (sum, part) in self.drawn_work.iter_mut().zip(spent.drawn) {
            *sum += part;
        }
        // A frame long enough to be seen as a freeze is told at once, with the part that took the time.
        let took = began.elapsed();
        if took >= SLOW_FRAME && log::on() {
            log::note(&format!(
                "slow frame: {} ms ({} ms ticking, {} ms laid out, {} ms handed to the GPU: {} ms drawn up, {} ms sent, \
                 {} ms shown; {} ms waiting for the screen: {} ms paced, {} ms for a picture); drawn up as {} ms comparing, \
                 {} ms copying to the GPU, {} ms readying glass, {} ms writing commands, {} ms taking in the GPU's times",
                took.as_millis(),
                (ticked - began).as_millis(),
                (painted - ticked).as_millis(),
                spent.handed().as_millis(),
                spent.drawn_up.as_millis(),
                spent.sent.as_millis(),
                spent.presented.as_millis(),
                spent.waiting().as_millis(),
                spent.paced.as_millis(),
                spent.acquired.as_millis(),
                spent.drawn[0].as_millis(),
                spent.drawn[1].as_millis(),
                spent.drawn[2].as_millis(),
                spent.drawn[3].as_millis(),
                spent.drawn[4].as_millis()
            ));
            if spent.acquired >= STALLED_PICTURE
                && let Some(held) = std::fs::read_to_string("/proc/self/status").ok().as_deref().and_then(held_memory)
            {
                log::note(&format!("the picture came after {} ms, the app holding {held}", spent.acquired.as_millis()));
            }
        }
        // A frame's work at speed (about 1.2 ms), whatever the gap (a zero gap read as a zero target held the top
        // clock), and only its work: told the sleep to the next refresh too, the system kept the top clock.
        self.hint.told(FRAME_TARGET, began.elapsed().saturating_sub(spent.waiting()));
    }

    pub fn pointer_down(&mut self, id: u64, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.state.pointer_down(id, x, y);
    }

    pub fn pointer_move(&mut self, id: u64, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.state.pointer_move(id, x, y);
    }

    pub fn pointer_up(&mut self, id: u64, y: f32) {
        self.state.pointer_up(id, self.point(0.0, y).1);
    }

    pub fn text(&mut self, text: &str) {
        if text.chars().all(|c| !c.is_control()) {
            self.state.type_text(text);
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        self.state.key(key, mods);
    }

    pub fn key_up(&mut self, key: Key) {
        self.state.key_up(key);
    }

    /// A right click at a point, in pixels.
    pub fn context(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.state.context(x, y);
    }

    /// The right button is let go of: what its drag began ends.
    pub fn context_end(&mut self) {
        self.state.create_side_up();
    }

    /// The middle button goes down or up at a point, in pixels: held, it moves the notes under it.
    pub fn middle(&mut self, pressed: bool, x: f32, y: f32) {
        if pressed {
            self.state.create_pan((x - self.inset.0) / self.scale, (y - self.inset.1) / self.scale);
        } else {
            self.state.create_side_up();
        }
    }

    /// Back: closes the top-most open layer, as Escape does; false when none was open.
    pub fn back(&mut self) -> bool {
        self.state.dismiss()
    }

    /// Notes every ten seconds how many frames were drawn, when the log is on: a phone that runs hot shows here.
    fn count_frame(&mut self) {
        if !log::on() {
            return;
        }
        let now = std::time::Instant::now();
        self.frames.1 += 1;
        self.slowest = self.slowest.max(now - self.last_frame);
        GAPS.with(|g| g.borrow_mut().push((now - self.last_frame).as_secs_f32() * 1e3));
        self.last_frame = now;
        let since = now - self.frames.0;
        if since.as_secs() >= 10 {
            let playing = self.state.telemetry.decks.iter().filter(|d| d.playing).count();
            let (dropouts, usage) = self.state.audio_health().unwrap_or_default();
            let [slow, late, device] = self.state.dropout_causes();
            let work = self.state.audio_work();
            let [calls, made, busy] = [0, 1, 2].map(|i| work[i] - self.audio_was[i]);
            self.audio_was = work;
            let frames = self.frames.1.max(1);
            let [ticking, laid, drawn_up, sent, shown, paced, acquired] =
                std::mem::take(&mut self.frame_work).map(|d| d.as_secs_f64() * 1e3 / f64::from(frames));
            let (glyphs, wipes) = self.painter.glyphs_made();
            let [compared, copied, glass, written, polled] =
                std::mem::take(&mut self.drawn_work).map(|d| d.as_secs_f64() * 1e3 / f64::from(frames));
            let [drawn, draws, passes, bytes] = std::mem::take(&mut self.gpu_sent);
            let drawn = drawn.max(1) as f64;
            let laid = format!(
                "each frame {ticking:.2} ms ticking, {laid:.2} ms laid out ({glyphs} glyphs drawn into the atlas, \
                 emptied {wipes} times), {:.2} ms handed to the GPU ({drawn_up:.2} drawn up as {compared:.2} \
                 comparing, {copied:.2} copying to the GPU, {glass:.2} readying glass, {written:.2} writing commands \
                 and {polled:.2} taking in the GPU's times, {sent:.2} sent, {shown:.2} shown) after {:.2} ms waiting \
                 for the screen ({paced:.2} paced, {acquired:.2} for a picture); each drawn frame {:.0} draws in \
                 {:.1} passes, {:.1} kB sent; ",
                drawn_up + sent + shown,
                paced + acquired,
                draws as f64 / drawn,
                passes as f64 / drawn,
                bytes as f64 / drawn / 1e3
            );
            let gpu = std::mem::take(&mut self.gpu_work);
            let laid = if gpu.frames > 0 {
                let [drawing, frost, copy] = gpu.ns.map(|ns| ns as f64 / 1e6 / f64::from(gpu.frames));
                format!("{laid}the GPU took {drawing:.2} ms drawing, {frost:.2} ms frosting, {copy:.2} ms copying; ")
            } else {
                laid
            };
            // What kept the player drawing, as it stood at the note.
            let [same, new, pics, changed, video] = std::mem::take(&mut self.frames_kept);
            let what = self.what_changed.take().map(|w| w.to_string()).unwrap_or_default();
            let laid = format!(
                "{laid}{same} kept as shown, drawn {new} new screen, {pics} pictures, {video} of video, {changed} \
                 changed ({what}); "
            );
            let pace = self.state.pace();
            let (gap, paced_by) = pace.gap();
            let kept = match self.state.listen.kept_by() {
                Some(why) if pace.lib => format!("kept drawing by {why}; "),
                _ => String::new(),
            };
            // Woken by the video, the page is drawn for each picture it brings, and at the gap only without one.
            let woken = if pace.video && pace.woken { ", besides each picture the video wakes it for" } else { "" };
            let kept = format!(
                "{kept}drawn at most every {} ms for {paced_by}{woken}{}; ",
                gap.as_millis(),
                if pace.severe { " held by severe heat" } else { "" }
            );
            let callbacks = if calls > 0.0 {
                format!(
                    "{:.0} audio callbacks a second of {:.1} ms each, {:.0} us each, {:.1}% of a core; ",
                    calls / since.as_secs_f64(),
                    made / calls / 1000.0,
                    busy / calls,
                    busy / since.as_secs_f64() / 1e4
                ) + &self.state.audio_core().map(core_speed).unwrap_or_default()
            } else {
                String::new()
            };
            let (slowest, slowest_core) = self.state.take_slowest();
            let locked: Vec<String> =
                // At its own tempo a keylocked deck plays unstretched: the stretcher only runs off it.
                self.state.keylocked().iter().map(|(d, pct)| {
                    format!("deck {d} at {pct:+.1}%{}", if pct.abs() < 0.01 { " (unstretched)" } else { "" })
                }).collect();
            let callbacks = format!(
                "{callbacks}slowest callback {slowest:.0} us on core {}; keylocked: {}; ",
                slowest_core.map_or_else(|| "?".into(), |c| c.to_string()),
                if locked.is_empty() { "none".into() } else { locked.join(", ") }
            );
            log::note(&format!(
                "{} frames in {:.1} s (longest gap {} ms, the screen's thread busy at most {} ms at once), {playing} decks playing, audio {usage}% of its time, \
                 {dropouts} dropouts, {device} told by the system (near misses: {slow} slow, {late} late); {laid}{kept}{callbacks}{}{}",
                self.frames.1,
                since.as_secs_f32(),
                self.slowest.as_millis(),
                self.busiest.as_millis(),
                log::power(),
                std::fs::read_to_string("/proc/self/status").ok().as_deref().and_then(held_memory).map_or_else(
                    String::new,
                    |held| {
                        let [songs, stems, restorer] = djsugar_engine::held::megabytes();
                        let models = djsugar_engine::held::models();
                        let malloc = djsugar_engine::held::allocator().map_or_else(String::new, |m| format!("; {m}"));
                        let gpu: Vec<String> = self.gpu_held.iter().map(|(k, mb)| format!("{k} {mb}")).collect();
                        let pool = self.gpu_pool.map_or_else(String::new, |(used, kept)| {
                            format!("; the GPU's allocator uses {used} of the {kept} MB it holds")
                        });
                        format!(
                            "; holding {held}; in songs {songs} MB, stems {stems} MB, restorer {restorer} MB; models: \
                             {models}{malloc}; GPU MB: {}{pool}",
                            gpu.join(", ")
                        )
                    }
                )
            ));
            self.frames = (now, 0);
            GAPS.with(|g| {
                let mut g = g.borrow_mut();
                g.sort_by(f32::total_cmp);
                let at = |q: f32| {
                    g.get(((g.len() as f32 * q) as usize).min(g.len().saturating_sub(1))).copied().unwrap_or(0.0)
                };
                let avg = g.iter().sum::<f32>() / g.len().max(1) as f32;
                log::note(&format!(
                    "perf: {} frames, present to present {avg:.2} ms on average, p50 {:.2}, p95 {:.2}, p99 {:.2} ms",
                    g.len(),
                    at(0.5),
                    at(0.95),
                    at(0.99)
                ));
                g.clear();
            });
            self.slowest = std::time::Duration::ZERO;
            self.busiest = std::time::Duration::ZERO;
        }
    }

    /// Notes how long the screen's thread just went without looking for input (see `busiest`).
    pub fn busy(&mut self, d: std::time::Duration) {
        self.busiest = self.busiest.max(d);
    }

    /// The deck shown on each side.
    pub fn fore(&self) -> [usize; 2] {
        self.state.fore()
    }

    /// Whether any key has been moved from where it shipped.
    pub fn moved_keys(&self) -> bool {
        !self.state.binds.is_empty()
    }

    /// Whether a deck plays.
    pub fn playing(&self) -> bool {
        self.state.telemetry.decks.iter().any(|d| d.playing)
    }

    /// Whether a deck plays or the mix is recorded: what an install would cut off.
    pub fn on_air(&self) -> bool {
        self.playing() || self.state.recorded_secs().is_some()
    }

    /// Quits, or asks first when music would stop (see `State::ask_quit`).
    pub fn ask_quit(&mut self) {
        self.state.ask_quit();
    }

    /// The DJ quit: with Ctrl+Q, the menu or the window, and said yes if asked.
    pub fn quit(&self) -> bool {
        self.state.quit
    }

    pub fn typing(&self) -> bool {
        self.state.typing()
    }

    /// The words of the field typed into, where its chosen stretch starts and its caret is, and a count that
    /// moves with each change made here.
    pub fn typed(&self) -> (String, usize, usize, u32) {
        let (t, a, b) = self.state.typed();
        (t, a, b, self.state.typed_rev)
    }

    /// The words and caret as the phone's keyboard left them.
    pub fn set_typed(&mut self, text: &str, anchor: usize, at: usize) {
        self.state.set_typed(text, anchor, at);
    }

    /// Whether a text field was touched since this was last asked.
    pub fn keys_asked(&mut self) -> bool {
        self.state.keys_asked()
    }

    /// With the log on, what can be touched and where, in the window's pixels, written beside the log at most
    /// twice a second when it changed: a test phone's script finds there where to tap by a target's name.
    fn dump_targets(&mut self) {
        let now = std::time::Instant::now();
        if self.targets_at.is_some_and(|t| now.duration_since(t).as_millis() < 500) {
            return;
        }
        self.targets_at = Some(now);
        let s = self.scale;
        let mut text = String::new();
        for h in &self.state.hits {
            let r = h.rect;
            let (cx, cy) = ((r.x + r.w * 0.5) * s + self.inset.0, (r.y + r.h * 0.5) * s + self.inset.1);
            let name = format!("{:?}", h.target).replace(' ', "");
            text.push_str(&format!("{name} {cx:.0} {cy:.0} {:.0} {:.0}\n", r.w * s, r.h * s));
        }
        if text != self.targets_text {
            if let Some(dir) = log::path().and_then(|p| p.parent().map(std::path::Path::to_path_buf)) {
                let _ = std::fs::write(dir.join("targets.txt"), &text);
            }
            self.targets_text = text;
        }
    }

    /// Every control on screen as its target name and x, y, w, h, for scripted tests.
    pub fn targets(&self) -> Vec<(String, [f32; 4])> {
        self.state.hits.iter().map(|h| (format!("{:?}", h.target), [h.rect.x, h.rect.y, h.rect.w, h.rect.h])).collect()
    }

    /// Opens the mapping editor on `mapping`, as if `port` were plugged in.
    pub fn edit_mapping(&mut self, port: &str, mapping: djsugar_controllers::format::DjSugarMapping) {
        self.state.editor = Some(Box::new(crate::editor_ui::Editor::new(port.to_owned(), None, mapping)));
    }

    /// What the editor heard, as if `port` had sent it.
    pub fn editor_hears(&mut self, bytes: &[u8]) {
        if let Some(e) = &mut self.state.editor {
            e.heard(bytes);
        }
    }

    /// Taps the topmost control named `name`; false when none is on screen.
    pub fn tap(&mut self, name: &str) -> bool {
        let Some(h) = self.state.hits.iter().rev().find(|h| format!("{:?}", h.target) == name) else { return false };
        let (x, y) = (h.rect.x + h.rect.w * 0.5, h.rect.y + h.rect.h * 0.5);
        self.state.pointer_down(0, x, y);
        self.state.pointer_up(0, y);
        true
    }

    /// Holds the topmost control named `name` long enough to open what holding it opens; false when none is on
    /// screen.
    pub fn hold(&mut self, name: &str) -> bool {
        let Some(h) = self.state.hits.iter().rev().find(|h| format!("{:?}", h.target) == name) else { return false };
        let (x, y) = (h.rect.x + h.rect.w * 0.5, h.rect.y + h.rect.h * 0.5);
        self.state.pointer_down(0, x, y);
        crate::clock::pass(std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64));
        self.state.tick();
        self.state.pointer_up(0, y);
        true
    }

    /// Drags the topmost control named `name` by (`dx`, `dy`) from its middle, as a finger that moves a frame at a
    /// time and comes to rest before it lifts: a list goes exactly as far as it was dragged, with no fling that
    /// glides on by however long the next frames take to draw.
    pub fn drag(&mut self, name: &str, dx: f32, dy: f32) -> bool {
        let Some(h) = self.state.hits.iter().rev().find(|h| format!("{:?}", h.target) == name) else { return false };
        let (x, y) = (h.rect.x + h.rect.w * 0.5, h.rect.y + h.rect.h * 0.5);
        self.state.pointer_down(0, x, y);
        for k in 1..=4 {
            let f = k as f32 / 4.0;
            crate::clock::pass(std::time::Duration::from_millis(16));
            self.state.pointer_move(0, x + dx * f, y + dy * f);
        }
        crate::clock::pass(std::time::Duration::from_millis(120));
        self.state.pointer_up(0, y + dy);
        true
    }

    /// The streaming search text.
    /// Files let go on the window: sounds and MIDI files onto Create while it is shown, else each of the app's
    /// own taken in as Import does, and what became of it said.
    pub fn dropped(&mut self, files: &[std::path::PathBuf]) {
        for f in files {
            if self.state.create_dropped(f) {
                continue;
            }
            self.state.status = Some(self.state.skins.take(f));
        }
    }

    /// The message on screen, if one is.
    pub fn toast(&self) -> Option<String> {
        self.state.toast.as_ref().filter(|t| crate::clock::elapsed(t.1) < state::TOAST).map(|t| t.0.clone())
    }

    pub fn query(&self) -> &str {
        &self.state.hub.query
    }

    pub fn release_all(&mut self) {
        self.state.release_all();
    }

    pub fn rescan(&mut self) {
        self.state.scan();
    }

    /// Coming back to the app: looks again unless it looked a short while ago.
    pub fn rescan_on_return(&mut self) {
        self.state.scan_on_return();
        self.state.lights.rig.recheck();
    }

    /// Looks again when the last look found nothing: the DJ may just have let the app read the music.
    pub fn rescan_if_empty(&mut self) {
        if self.state.found == 0 && !self.state.scanning() {
            self.state.scan();
        }
    }

    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) {
        let (x, y) = self.point(x, y);
        self.state.wheel(x, y, dy);
    }

    /// The modifier keys held now, for the wheel and drags.
    pub fn wheel_mods(&mut self, m: Mods) {
        self.state.wheel_mods = m;
    }

    pub fn pinch(&mut self, x: f32, y: f32, by: f32) {
        let (x, y) = self.point(x, y);
        self.state.pinch(x, y, by);
    }
}

/// A line for the system's own log: Android's, under the tag `djsugar`, on phones and stderr elsewhere.
pub fn system_log(msg: &str) {
    #[cfg(target_os = "android")]
    {
        #[allow(unsafe_code, reason = "liblog is the platform log sink")]
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
        }
        if let Ok(text) = std::ffi::CString::new(msg) {
            #[allow(unsafe_code, reason = "both strings are NUL terminated and live for the call")]
            unsafe {
                __android_log_write(4, c"djsugar".as_ptr(), text.as_ptr());
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    eprintln!("djsugar: {msg}");
}

/// Startup and failure notes, which reach the system's log whether or not the DJ keeps one.
pub fn diag(msg: &str) {
    system_log(msg);
    log::keep(msg);
}

/// Logs how long a startup stage took since the process began.
pub fn stage(name: &str) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = START.get_or_init(std::time::Instant::now).elapsed();
    diag(&format!("{name} at {} ms", t.as_millis()));
}

/// Asks the device which picture codecs it decodes, so YouTube pictures come in the best of them.
pub fn video_codecs() {
    crate::video::codecs::install();
}

pub fn fail(e: &dyn std::fmt::Display) -> ! {
    diag(&e.to_string());
    std::process::exit(1);
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub mod native {
    use std::sync::Arc;

    use sugar_ui::Renderer;
    use winit::application::ApplicationHandler;
    use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::keyboard::{Key as WKey, NamedKey};
    use winit::window::{Window, WindowId};

    use crate::{Key, Mods, Reader, Ui, fail};

    const MOUSE: u64 = u64::MAX;

    struct Gpu {
        window: Arc<Window>,
        renderer: Renderer<'static>,
    }

    /// A view's window.
    #[cfg(not(target_os = "ios"))]
    struct Own {
        id: u32,
        gpu: Gpu,
        shown: bool,
        front: u32,
        ime: bool,
    }

    struct Native {
        ui: Ui,
        gpu: Option<Gpu>,
        cursor: (f32, f32),
        mods: Mods,
        started: bool,
        ime: bool,
        drawn: bool,
        /// When the next frame is due, where the app spaces frames to the screen's refresh itself.
        next: Option<std::time::Instant>,
        /// The rate of the screen the window is on, in millihertz, read as it opens, moves or changes size.
        hz: Option<u32>,
        /// Create's views in windows of their own.
        #[cfg(not(target_os = "ios"))]
        owns: Vec<Own>,
        /// The venue screens' windows on the other monitors.
        #[cfg(not(target_os = "ios"))]
        outs: crate::video::out::display_window::Outs,
    }

    impl Native {
        /// The screen's rate in millihertz, held to the Frame rate setting's cap, for the display link to ask.
        fn capped_hz(&self) -> Option<u32> {
            let cap = self.ui.frame_cap().map(|c| u32::from(c) * 1000);
            match (self.hz, cap) {
                (Some(hz), Some(cap)) => Some(hz.min(cap)),
                (hz, cap) => hz.or(cap),
            }
        }

        fn resize(&mut self) {
            let Some(gpu) = &mut self.gpu else { return };
            let size = gpu.window.inner_size();
            // On iOS the inner size is the safe area within the whole screen the app draws on.
            #[cfg(target_os = "ios")]
            let size = {
                let (safe, at) = (size, gpu.window.inner_position().unwrap_or_default());
                let all = gpu.window.outer_size();
                let (l, t) = (at.x.max(0) as u32, at.y.max(0) as u32);
                let (r, b) = (all.width.saturating_sub(safe.width + l), all.height.saturating_sub(safe.height + t));
                crate::set_insets([l, t, r, b]);
                all
            };
            gpu.renderer.resize(size.width, size.height);
            self.ui.resize(size.width, size.height, gpu.window.scale_factor() as f32 * crate::UI_SCALE);
            gpu.window.request_redraw();
            self.rate();
        }

        /// Paces frames to the rate of the screen the window is on now, said once in the log at each change.
        fn rate(&mut self) {
            let Some(gpu) = &mut self.gpu else { return };
            let hz = gpu.window.current_monitor().and_then(|m| m.refresh_rate_millihertz());
            if hz == self.hz {
                return;
            }
            let why =
                if self.hz.is_none() { "as the window opened" } else { "the window went to another screen or mode" };
            self.hz = hz;
            if let Some(mhz) = hz {
                gpu.renderer.refresh(mhz as f32 / 1000.0);
            }
            crate::log::note(&format!(
                "frames paced to the screen's {} Hz, {why}, presented {}",
                hz.map_or("unknown, taken as 240".into(), |m| format!("{:.2}", m as f32 / 1000.0)),
                if gpu.renderer.paced_by_app() { "newest at each refresh (mailbox)" } else { "in turn (fifo)" }
            ));
        }

        fn redraw(&mut self) {
            let Some(gpu) = &self.gpu else { return };
            let typing = self.ui.typing();
            if typing != self.ime {
                self.ime = typing;
                gpu.window.set_ime_allowed(typing);
            }
            if let Some((w, h)) = self.ui.wanted_size() {
                let mini = self.ui.mini();
                // The mini player is smaller than the app may be made, and stays above other windows.
                let least = if mini { 120.0 } else { 320.0 };
                gpu.window.set_min_inner_size(Some(winit::dpi::LogicalSize::new(least, least)));
                let _ = gpu.window.request_inner_size(winit::dpi::PhysicalSize::new(w, h));
                gpu.window.set_window_level(if mini {
                    winit::window::WindowLevel::AlwaysOnTop
                } else {
                    winit::window::WindowLevel::Normal
                });
            }
            gpu.window.request_redraw();
        }
    }

    #[cfg(not(target_os = "ios"))]
    impl Native {
        /// Opens the windows newly wanted, shuts those no longer, and puts them away or up with the page.
        fn owns_step(&mut self, event_loop: &ActiveEventLoop) {
            let wanted = self.ui.windows();
            if wanted.is_empty() && self.owns.is_empty() {
                return;
            }
            self.owns.retain(|o| wanted.iter().any(|w| w.id == o.id));
            self.ui.windows_gone(|id| wanted.iter().any(|w| w.id == id));
            // The main window's frames move everything along: put away, the others go with it.
            let away = self.gpu.as_ref().is_some_and(|g| g.window.is_minimized() == Some(true));
            for mut w in wanted {
                w.shown &= !away;
                if let Some(o) = self.owns.iter_mut().find(|o| o.id == w.id) {
                    if o.shown != w.shown {
                        o.shown = w.shown;
                        o.gpu.window.set_visible(w.shown);
                    }
                    if w.front > std::mem::replace(&mut o.front, w.front) {
                        o.gpu.window.set_minimized(false);
                        o.gpu.window.focus_window();
                    }
                    continue;
                }
                if !w.shown {
                    continue;
                }
                let attrs = Window::default_attributes()
                    .with_title(w.title)
                    .with_min_inner_size(winit::dpi::LogicalSize::new(360.0, 240.0))
                    .with_inner_size(winit::dpi::PhysicalSize::new(w.size.0, w.size.1));
                let made = event_loop.create_window(attrs).map_err(|e| e.to_string()).and_then(|window| {
                    let (window, size) = (Arc::new(window), w.size);
                    // The main window waits for the refresh; waiting here too would halve the rate of both.
                    let vsync = sugar_ui::Vsync::Fast;
                    let backend = crate::settings::renderer();
                    let renderer = Renderer::new(window.clone(), size.0, size.1, None, None, backend, vsync)
                        .map_err(|e| e.to_string())?;
                    Ok(Gpu { window, renderer })
                });
                match made {
                    Ok(gpu) => {
                        self.owns.push(Own { id: w.id, gpu, shown: true, front: w.front, ime: false });
                        self.own_resize(self.owns.len() - 1);
                    }
                    Err(e) => {
                        crate::log::note(&format!("a view's own window could not be opened: {e}"));
                        self.ui.window_closed(w.id);
                    }
                }
                if let Some(gpu) = &self.gpu {
                    gpu.window.request_redraw();
                }
            }
        }

        fn own_resize(&mut self, i: usize) {
            let o = &mut self.owns[i];
            let size = o.gpu.window.inner_size();
            o.gpu.renderer.resize(size.width, size.height);
            self.ui.window_resize(o.id, size.width, size.height, o.gpu.window.scale_factor() as f32 * crate::UI_SCALE);
            o.gpu.window.request_redraw();
        }

        /// Draws the views' windows, after the main one has.
        fn owns_draw(&mut self) {
            let typing = self.ui.typing();
            for o in self.owns.iter_mut().filter(|o| o.shown) {
                if typing != o.ime {
                    o.ime = typing;
                    o.gpu.window.set_ime_allowed(typing);
                }
                o.gpu.window.pre_present_notify();
                self.ui.window_render(o.id, &mut o.gpu.renderer);
            }
        }

        /// What only a view's own window does on `event`; true when that is all there is to it. The rest is the
        /// same in every window, aimed at the one it came to.
        fn own_event(&mut self, i: usize, event: &WindowEvent) -> bool {
            match event {
                WindowEvent::CloseRequested => {
                    let o = self.owns.remove(i);
                    self.ui.window_closed(o.id);
                }
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.own_resize(i),
                WindowEvent::RedrawRequested => {
                    let o = &mut self.owns[i];
                    o.gpu.window.pre_present_notify();
                    self.ui.window_render(o.id, &mut o.gpu.renderer);
                    return true;
                }
                WindowEvent::Moved(_) => return true,
                _ => return false,
            }
            self.redraw();
            true
        }
    }

    impl ApplicationHandler for Native {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            crate::stage("resumed");
            djsugar_engine::background::set_away(false);
            djsugar_light::home::torch::away(false);
            if self.gpu.is_some() {
                return;
            }
            if self.started {
                self.ui.rescan_on_return();
            }
            self.started = true;
            let attrs = Window::default_attributes()
                .with_title("DJ Sugar")
                .with_min_inner_size(winit::dpi::LogicalSize::new(320.0, 320.0))
                .with_fullscreen(
                    std::env::args()
                        .any(|a| a == "-f" || a == "--full-screen")
                        .then_some(winit::window::Fullscreen::Borderless(None)),
                );
            let window = Arc::new(event_loop.create_window(attrs).unwrap_or_else(|e| fail(&e)));
            let size = window.inner_size();
            crate::stage("window");
            let kept = crate::store::dir().map(|d| d.join("cache"));
            let (backend, vsync) = (crate::settings::renderer(), self.ui.state.settings.vsync());
            let renderer =
                Renderer::new(window.clone(), size.width, size.height, kept.as_deref(), None, backend, vsync)
                    .unwrap_or_else(|e| fail(&e));
            crate::stage("gpu ready");
            crate::log::drawn_by(&renderer.about);
            #[cfg(target_os = "ios")]
            crate::signin::window(window.clone());
            crate::promotion::start(window.clone());
            self.gpu = Some(Gpu { window, renderer });
            self.hz = None;
            self.ime = false;
            self.resize();
            self.redraw();
        }

        /// A sign-in page over the app is looked at once a second until it answers.
        #[cfg(target_os = "ios")]
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            use winit::event_loop::ControlFlow;
            let flow = if crate::signin::tick() {
                ControlFlow::WaitUntil(std::time::Instant::now() + std::time::Duration::from_secs(1))
            } else {
                ControlFlow::Wait
            };
            event_loop.set_control_flow(flow);
        }

        /// Frames the app spaces itself are asked for when due.
        #[cfg(not(target_os = "ios"))]
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            use winit::event_loop::ControlFlow;
            self.owns_step(event_loop);
            let screens = self.outs.step(event_loop, self.gpu.as_ref().map(|g| &*g.window));
            let wake = |at: Option<std::time::Instant>| match at.into_iter().chain(screens).min() {
                Some(at) => ControlFlow::WaitUntil(at),
                None => ControlFlow::Wait,
            };
            match self.next {
                Some(at) if at <= std::time::Instant::now() => {
                    self.next = None;
                    if let Some(gpu) = &self.gpu {
                        gpu.window.request_redraw();
                    }
                    event_loop.set_control_flow(wake(None));
                }
                next => event_loop.set_control_flow(wake(next)),
            }
        }

        fn suspended(&mut self, _: &ActiveEventLoop) {
            crate::stage("suspended");
            djsugar_engine::background::set_away(true);
            djsugar_light::home::torch::away(true);
            self.ui.release_all();
            if cfg!(target_os = "android") {
                self.drawn = false;
                self.gpu = None;
            }
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            #[cfg(not(target_os = "ios"))]
            if self.outs.owns(id) {
                return;
            }
            #[cfg(not(target_os = "ios"))]
            {
                let own = self.owns.iter().position(|o| o.gpu.window.id() == id);
                self.ui.aim(own.map(|i| self.owns[i].id));
                if let Some(i) = own
                    && self.own_event(i, &event)
                {
                    return;
                }
            }
            #[cfg(target_os = "ios")]
            let _ = id;
            match event {
                WindowEvent::CloseRequested => {
                    self.ui.ask_quit();
                    if self.ui.quit() {
                        event_loop.exit();
                    }
                    self.redraw();
                }
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.resize(),
                WindowEvent::Moved(_) => self.rate(),
                WindowEvent::RedrawRequested => {
                    let capped = self.capped_hz();
                    if let Some(gpu) = &mut self.gpu {
                        gpu.window.pre_present_notify();
                        self.ui.render(&mut gpu.renderer);
                        #[cfg(not(target_os = "ios"))]
                        self.owns_draw();
                        let Some(gpu) = &mut self.gpu else { return };
                        if !self.drawn {
                            self.drawn = true;
                            crate::stage("first frame");
                            #[cfg(target_os = "android")]
                            crate::android::test_mint();
                        }
                        let shown = gpu.window.inner_size();
                        let seen = shown.width > 0 && shown.height > 0;
                        // Where the screen's display link spaces frames, it asks for the next at the pace's rate.
                        if seen && self.ui.animating() && !crate::promotion::want(self.ui.frame_gap(), capped) {
                            if gpu.renderer.paced_by_app() {
                                // Uncapped, one frame per refresh, drawn as soon as the last one is shown, never queued;
                                // a cap, even past the screen's rate with V-Sync off, is held by the clock instead.
                                let refresh = crate::refresh_gap(self.hz);
                                let gap =
                                    if self.ui.frame_cap().is_some() { std::time::Duration::ZERO } else { refresh };
                                self.next = Some(std::time::Instant::now() + gap.max(self.ui.frame_gap()));
                            } else if self.ui.frame_gap() > std::time::Duration::ZERO {
                                // V-Sync holds frames to the screen's rate; a cap or a rest below it is kept by the clock.
                                self.next = Some(std::time::Instant::now() + self.ui.frame_gap());
                            } else {
                                gpu.window.request_redraw();
                            }
                        }
                    }
                }
                WindowEvent::CursorLeft { .. } => {
                    self.ui.pointer_move(MOUSE, f32::NEG_INFINITY, f32::NEG_INFINITY);
                    self.redraw();
                }
                WindowEvent::CursorMoved { position, .. } => {
                    self.cursor = (position.x as f32, position.y as f32);
                    self.ui.pointer_move(MOUSE, self.cursor.0, self.cursor.1);
                    self.redraw();
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    let (x, y) = self.cursor;
                    match (button, state) {
                        (MouseButton::Left, ElementState::Pressed) => self.ui.pointer_down(MOUSE, x, y),
                        (MouseButton::Left, ElementState::Released) => self.ui.pointer_up(MOUSE, y),
                        (MouseButton::Right, ElementState::Pressed) => self.ui.context(x, y),
                        (MouseButton::Right, ElementState::Released) => self.ui.context_end(),
                        (MouseButton::Middle, state) => self.ui.middle(state == ElementState::Pressed, x, y),
                        (MouseButton::Back, ElementState::Pressed) => {
                            self.ui.back();
                        }
                        _ => {}
                    }
                    if self.ui.quit() {
                        event_loop.exit();
                    }
                    self.redraw();
                }
                WindowEvent::Focused(false) => {
                    self.ui.release_all();
                    self.redraw();
                }
                WindowEvent::Ime(Ime::Commit(t)) => {
                    self.ui.text(&t);
                    self.redraw();
                }
                WindowEvent::ModifiersChanged(m) => {
                    let m = m.state();
                    let (ctrl, meta) = if cfg!(target_os = "macos") {
                        (m.super_key(), m.control_key())
                    } else {
                        (m.control_key(), m.super_key())
                    };
                    self.mods = Mods { shift: m.shift_key(), ctrl, alt: m.alt_key(), meta };
                    self.ui.wheel_mods(self.mods);
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    self.ui.wheel_mods(self.mods);
                    self.ui.state.wheel_pixels = matches!(delta, MouseScrollDelta::PixelDelta(_));
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(x, y) => (if y == 0.0 { x } else { y }) * 44.0,
                        MouseScrollDelta::PixelDelta(p) => (if p.y == 0.0 { p.x } else { p.y }) as f32,
                    };
                    self.ui.wheel(self.cursor.0, self.cursor.1, dy);
                    self.redraw();
                }
                WindowEvent::PinchGesture { delta, .. } => {
                    self.ui.pinch(self.cursor.0, self.cursor.1, delta as f32);
                    self.redraw();
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    let ctrl = self.mods.ctrl && event.state == ElementState::Pressed;
                    let Some(key) = key_of(&event.logical_key, event.physical_key, ctrl) else { return };
                    if event.state == ElementState::Released {
                        self.ui.key_up(key);
                        return;
                    }
                    match key {
                        Key::Char(_) if self.ui.typing() && !self.mods.ctrl => {
                            if let Some(t) = &event.text {
                                self.ui.text(t);
                            }
                        }
                        // Held keys repeat only where repeating means something.
                        Key::F(_) | Key::Char(_) if event.repeat => {}
                        key => self.ui.key(key, self.mods),
                    }
                    if self.ui.quit() {
                        event_loop.exit();
                    }
                    self.redraw();
                }
                WindowEvent::Touch(t) => {
                    let (x, y) = (t.location.x as f32, t.location.y as f32);
                    match t.phase {
                        TouchPhase::Started => self.ui.pointer_down(t.id, x, y),
                        TouchPhase::Moved => self.ui.pointer_move(t.id, x, y),
                        TouchPhase::Ended | TouchPhase::Cancelled => self.ui.pointer_up(t.id, y),
                    }
                    if self.ui.quit() {
                        event_loop.exit();
                    }
                    self.redraw();
                }
                _ => {}
            }
        }
    }

    /// A key as the app names it; None for modifiers and keys it has no use for.
    fn key_of(k: &WKey, at: winit::keyboard::PhysicalKey, ctrl: bool) -> Option<Key> {
        Some(match k {
            WKey::Named(n) => match n {
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Delete => Key::Delete,
                NamedKey::Escape | NamedKey::BrowserBack | NamedKey::GoBack => Key::Escape,
                NamedKey::Enter => Key::Enter,
                NamedKey::Tab => Key::Tab,
                NamedKey::Space => Key::Space,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::F1 => Key::F(1),
                NamedKey::F2 => Key::F(2),
                NamedKey::F3 => Key::F(3),
                NamedKey::F4 => Key::F(4),
                NamedKey::F5 => Key::F(5),
                NamedKey::F6 => Key::F(6),
                NamedKey::F7 => Key::F(7),
                NamedKey::F8 => Key::F(8),
                NamedKey::F9 => Key::F(9),
                NamedKey::F10 => Key::F(10),
                NamedKey::F11 => Key::F(11),
                NamedKey::F12 => Key::F(12),
                NamedKey::MediaPlayPause => Key::PlayPause,
                NamedKey::MediaTrackNext => Key::NextTrack,
                NamedKey::MediaTrackPrevious => Key::PrevTrack,
                _ => return None,
            },
            WKey::Character(s) => Key::Char(crate::keys::deck_char(s.chars().next()?, us_char(at), ctrl)),
            _ => return None,
        })
    }

    /// The character a US layout has on the key at `at`.
    fn us_char(at: winit::keyboard::PhysicalKey) -> Option<char> {
        use winit::keyboard::KeyCode as C;
        let winit::keyboard::PhysicalKey::Code(code) = at else { return None };
        const LETTERS: [C; 26] = [
            C::KeyA,
            C::KeyB,
            C::KeyC,
            C::KeyD,
            C::KeyE,
            C::KeyF,
            C::KeyG,
            C::KeyH,
            C::KeyI,
            C::KeyJ,
            C::KeyK,
            C::KeyL,
            C::KeyM,
            C::KeyN,
            C::KeyO,
            C::KeyP,
            C::KeyQ,
            C::KeyR,
            C::KeyS,
            C::KeyT,
            C::KeyU,
            C::KeyV,
            C::KeyW,
            C::KeyX,
            C::KeyY,
            C::KeyZ,
        ];
        const DIGITS: [C; 10] = [
            C::Digit0,
            C::Digit1,
            C::Digit2,
            C::Digit3,
            C::Digit4,
            C::Digit5,
            C::Digit6,
            C::Digit7,
            C::Digit8,
            C::Digit9,
        ];
        if let Some(i) = LETTERS.iter().position(|&k| k == code) {
            return Some(char::from(b'a' + i as u8));
        }
        if let Some(i) = DIGITS.iter().position(|&k| k == code) {
            return Some(char::from(b'0' + i as u8));
        }
        Some(match code {
            C::Minus => '-',
            C::Equal => '=',
            C::BracketLeft => '[',
            C::BracketRight => ']',
            C::Backslash => '\\',
            C::Semicolon => ';',
            C::Quote => '\'',
            C::Backquote => '`',
            C::Comma => ',',
            C::Period => '.',
            C::Slash => '/',
            _ => return None,
        })
    }

    pub fn run(event_loop: EventLoop<()>, read: Reader) {
        crate::video_codecs();
        let mut app = Native {
            ui: Ui::new(read),
            gpu: None,
            cursor: (0.0, 0.0),
            mods: Mods::default(),
            started: false,
            ime: false,
            drawn: false,
            next: None,
            hz: None,
            #[cfg(not(target_os = "ios"))]
            owns: Vec::new(),
            #[cfg(not(target_os = "ios"))]
            outs: Default::default(),
        };
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        app.ui.owns_windows();
        event_loop.run_app(&mut app).unwrap_or_else(|e| fail(&e));
    }
}

#[cfg(not(target_os = "ios"))]
mod potoken;

#[cfg(any(target_os = "android", test))]
mod current;
#[cfg(target_os = "android")]
mod droid;
#[cfg(any(target_os = "android", all(test, unix)))]
mod end;
#[cfg(any(target_os = "android", test))]
mod pointer;

#[cfg(target_os = "android")]
pub(crate) mod android {
    use std::io::Read;

    use sugar_droid::App as AndroidApp;

    /// The activity now running: the system may destroy it and make another in the same process, which then runs
    /// `android_main` again.
    static APP: crate::current::Latest<AndroidApp> = crate::current::Latest::new();

    fn read(name: &str) -> Option<Vec<u8>> {
        let path = std::ffi::CString::new(format!("samples/{name}")).ok()?;
        let mut asset = APP.get()?.asset_manager().open(&path)?;
        let mut bytes = Vec::with_capacity(asset.length());
        asset.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    /// Whether the app may use all that `names` names for this system version; the user is asked, in one go, for
    /// what it may not: the system shows one question at a time and drops a second one asked meanwhile.
    fn permit(app: &AndroidApp, names: &[&str]) -> jni::errors::Result<bool> {
        permit_or_ask(app, names, true)
    }

    /// Whether each permission is given; the missing ones asked for when `ask`.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    fn permit_or_ask(app: &AndroidApp, names: &[&str], ask: bool) -> jni::errors::Result<bool> {
        use jni::objects::{JObject, JValue};
        use jni::{jni_sig, jni_str};
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            let mut missing = Vec::new();
            for &name in names {
                let perm = env.new_string(name)?;
                let sig = jni_sig!("(Ljava/lang/String;)I");
                let args = [JValue::Object(&perm)];
                if env.call_method(&activity, jni_str!("checkSelfPermission"), sig, &args)?.i()? != 0 {
                    missing.push(perm);
                }
            }
            if let Some(first) = missing.first().filter(|_| ask) {
                let list = env.new_object_array(missing.len() as i32, jni_str!("java/lang/String"), first)?;
                for (i, perm) in missing.iter().enumerate().skip(1) {
                    list.set_element(env, i, perm)?;
                }
                env.call_method(
                    &activity,
                    jni_str!("requestPermissions"),
                    jni_sig!("([Ljava/lang/String;I)V"),
                    &[JValue::Object(&list), JValue::Int(1)],
                )?;
            }
            Ok(missing.is_empty())
        })
    }

    /// Puts the package's controller mappings in the app's own folder, where they are read as files. The package
    /// carries a mark of what they are, so this is done once for each set of them.
    fn unpack_mappings(app: &AndroidApp) {
        let whole = |name: &std::ffi::CStr| {
            let mut asset = app.asset_manager().open(name)?;
            let mut bytes = Vec::with_capacity(asset.length());
            asset.read_to_end(&mut bytes).ok().map(|_| bytes)
        };
        let (Some(data), Some(mark)) = (app.internal_data_path(), whole(c"controllers.mark")) else { return };
        let (to, marked) = (data.join("controllers"), data.join("controllers.mark"));
        if std::fs::read(&marked).is_ok_and(|have| have == mark) {
            return;
        }
        let Some(names) = app.asset_manager().open_dir(c"controllers") else { return };
        let _ = std::fs::remove_dir_all(&to);
        if std::fs::create_dir_all(&to).is_err() {
            return;
        }
        for name in names {
            let Ok(file) = name.to_str() else { continue };
            let Ok(path) = std::ffi::CString::new(format!("controllers/{file}")) else { continue };
            match whole(&path).map(|bytes| std::fs::write(to.join(file), bytes)) {
                Some(Ok(())) => {}
                _ => return crate::diag(&format!("could not unpack the mapping {file}")),
            }
        }
        let _ = std::fs::write(marked, mark);
    }

    /// Asks, where the phone wants it asked, that what plays may be shown among its notifications.
    pub(crate) fn notices() {
        if let Some(app) = APP.get() {
            let _ = permit(&app, &["android.permission.POST_NOTIFICATIONS"]);
        }
    }

    /// Whether the microphone may be used; when not, the user is asked.
    pub(crate) fn mic() -> bool {
        APP.get().is_some_and(|app| permit(&app, &["android.permission.RECORD_AUDIO"]).unwrap_or(false))
    }

    /// Whether the microphone may be used, without asking.
    pub(crate) fn mic_granted() -> bool {
        APP.get().is_some_and(|app| permit_or_ask(&app, &["android.permission.RECORD_AUDIO"], false).unwrap_or(false))
    }

    /// Hides the status and navigation bars; a swipe from the edge shows them for a moment.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    pub(crate) fn immersive(app: &AndroidApp) {
        use jni::objects::{JObject, JValue};
        use jni::{jni_sig, jni_str};
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            let window =
                env.call_method(&activity, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?.l()?;
            let out = (|| {
                let c = env
                    .call_method(
                        &window,
                        jni_str!("getInsetsController"),
                        jni_sig!("()Landroid/view/WindowInsetsController;"),
                        &[],
                    )?
                    .l()?;
                let bars = env
                    .call_static_method(
                        jni_str!("android/view/WindowInsets$Type"),
                        jni_str!("systemBars"),
                        jni_sig!("()I"),
                        &[],
                    )?
                    .i()?;
                // Bars shown by a swipe hide again by themselves.
                env.call_method(&c, jni_str!("setSystemBarsBehavior"), jni_sig!("(I)V"), &[JValue::Int(2)])?;
                env.call_method(&c, jni_str!("hide"), jni_sig!("(I)V"), &[JValue::Int(bars)])?;
                Ok(())
            })();
            if out.is_err() {
                env.exception_clear();
            }
            out
        });
    }

    /// Calls one of the screen's own methods (`Stage.java`), its failure let go.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    fn stage<T: Default>(
        app: &AndroidApp,
        call: impl FnOnce(&mut jni::Env, &jni::objects::JObject) -> jni::errors::Result<T>,
    ) -> T {
        use jni::objects::JObject;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<T> {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            let out = call(env, &activity);
            if out.is_err() {
                env.exception_clear();
            }
            Ok(out.unwrap_or_default())
        })
        .unwrap_or_default()
    }

    /// What the bars, cutout and rounded corners take in from each edge (left, top, right, bottom) in pixels.
    /// A rounded corner's curve stays outside a box about three tenths of its radius in from both its sides.
    pub(crate) fn safe(app: &AndroidApp) -> [u32; 4] {
        use jni::objects::JValue;
        use jni::{jni_sig, jni_str};
        stage(app, |env, activity| {
            let window =
                env.call_method(activity, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?.l()?;
            let decor =
                env.call_method(&window, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"), &[])?.l()?;
            let sig = jni_sig!("()Landroid/view/WindowInsets;");
            let w = env.call_method(&decor, jni_str!("getRootWindowInsets"), sig, &[])?.l()?;
            if w.is_null() {
                return Ok([0; 4]);
            }
            let kind = |env: &mut jni::Env, name| -> jni::errors::Result<i32> {
                env.call_static_method(jni_str!("android/view/WindowInsets$Type"), name, jni_sig!("()I"), &[])?.i()
            };
            let types = kind(env, jni_str!("systemBars"))? | kind(env, jni_str!("displayCutout"))?;
            let sig = jni_sig!("(I)Landroid/graphics/Insets;");
            let i = env.call_method(&w, jni_str!("getInsetsIgnoringVisibility"), sig, &[JValue::Int(types)])?.l()?;
            let mut e = [0i32; 4];
            for (at, name) in
                [jni_str!("left"), jni_str!("top"), jni_str!("right"), jni_str!("bottom")].into_iter().enumerate()
            {
                e[at] = env.get_field(&i, name, jni_sig!("I"))?.i()?;
            }
            // Corners top-left, top-right, bottom-right, bottom-left, and the two edges each one reaches.
            for (corner, sides) in [[0, 1], [2, 1], [2, 3], [0, 3]].into_iter().enumerate() {
                let sig = jni_sig!("(I)Landroid/view/RoundedCorner;");
                let c = env.call_method(&w, jni_str!("getRoundedCorner"), sig, &[JValue::Int(corner as i32)])?.l()?;
                if c.is_null() {
                    continue;
                }
                let r = env.call_method(&c, jni_str!("getRadius"), jni_sig!("()I"), &[])?.i()? * 3 / 10;
                for s in sides {
                    e[s] = e[s].max(r);
                }
            }
            Ok(e.map(|v| v.clamp(0, 0xffff) as u32))
        })
    }

    /// Opens the phone's keyboard on `text`, its chosen stretch from `anchor` to `at` (in characters); `open`
    /// false only tells it the words and caret changed.
    pub(crate) fn keyboard_on(app: &AndroidApp, text: &str, anchor: usize, at: usize, open: bool) {
        use jni::objects::JValue;
        use jni::{jni_sig, jni_str};
        stage(app, |env, activity| {
            let words = env.new_string(text)?;
            let to = |n: usize| JValue::Int(i32::try_from(n).unwrap_or(i32::MAX));
            env.call_method(
                activity,
                jni_str!("typeInto"),
                jni_sig!("(Ljava/lang/String;IIZ)V"),
                &[JValue::Object(&words), to(anchor), to(at), JValue::Bool(open)],
            )?;
            Ok(())
        });
    }

    /// Tells the screen whether a deck plays: it holds the screen on through a wake lock while one does.
    pub(crate) fn keep_awake(on: bool) {
        use jni::objects::JValue;
        use jni::{jni_sig, jni_str};
        let Some(app) = APP.get() else { return };
        stage(&app, |env, activity| {
            env.call_method(activity, jni_str!("playing"), jni_sig!("(Z)V"), &[JValue::Bool(on)])?;
            Ok(())
        });
    }

    /// Turns on or off the activity alias that opens the app when a controller is plugged in.
    pub(crate) fn open_on_plug(on: bool) {
        use jni::objects::JValue;
        use jni::{jni_sig, jni_str};
        let Some(app) = APP.get() else { return };
        stage(&app, |env, activity| {
            let name = env.new_string("app.djsugar.Plugged")?;
            let sig = jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V");
            let args = [JValue::Object(activity), JValue::Object(&name)];
            let alias = env.new_object(jni_str!("android/content/ComponentName"), sig, &args)?;
            let sig = jni_sig!("()Landroid/content/pm/PackageManager;");
            let pm = env.call_method(activity, jni_str!("getPackageManager"), sig, &[])?.l()?;
            // Enabled is 1 and disabled 2; DONT_KILL_APP (1) keeps the app running.
            let state = JValue::Int(if on { 1 } else { 2 });
            let sig = jni_sig!("(Landroid/content/ComponentName;II)V");
            env.call_method(
                &pm,
                jni_str!("setComponentEnabledSetting"),
                sig,
                &[JValue::Object(&alias), state, JValue::Int(1)],
            )?;
            Ok(())
        });
    }

    /// Every country code the platform knows (`Locale.getISOCountries`).
    pub(crate) fn countries() -> Vec<String> {
        use jni::objects::{JObjectArray, JString};
        use jni::{jni_sig, jni_str};
        let Some(app) = APP.get() else { return Vec::new() };
        stage(&app, |env, _| {
            let sig = jni_sig!("()[Ljava/lang/String;");
            let o = env.call_static_method(jni_str!("java/util/Locale"), jni_str!("getISOCountries"), sig, &[])?.l()?;
            let all = env.cast_local::<JObjectArray>(o)?;
            let mut out = Vec::new();
            for i in 0..all.len(env)? {
                let e = all.get_element(env, i)?;
                out.push(env.cast_local::<JString>(e)?.try_to_string(env)?);
            }
            Ok(out)
        })
    }

    /// The device time zone's lead on UTC now, in seconds (`TimeZone.getDefault().getOffset`).
    pub(crate) fn utc_offset() -> i64 {
        use jni::objects::JValue;
        use jni::{jni_sig, jni_str};
        let Some(app) = APP.get() else { return 0 };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        stage(&app, |env, _| {
            let sig = jni_sig!("()Ljava/util/TimeZone;");
            let tz = env.call_static_method(jni_str!("java/util/TimeZone"), jni_str!("getDefault"), sig, &[])?.l()?;
            let ms = env.call_method(&tz, jni_str!("getOffset"), jni_sig!("(J)I"), &[JValue::Long(now as i64)])?.i()?;
            Ok(i64::from(ms) / 1000)
        })
    }

    /// Asks for the microphone for party mode's loudness; whether it may be used now.
    pub(crate) fn permit_mic() -> bool {
        APP.get().is_some_and(|app| permit(&app, &["android.permission.RECORD_AUDIO"]).unwrap_or(false))
    }

    static MIC_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static MIC_LEVEL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// The room's loudness for party mode, as RMS 0 to 1: an `AudioRecord` read on a thread of its own while
    /// `on`, each tenth of a second summed to that one number, the sound itself never kept or sent.
    pub(crate) fn mic_level(on: bool) -> f32 {
        use std::sync::atomic::Ordering;
        static TRIED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // A microphone refused or taken is tried again only after half a minute.
        if on && !MIC_ON.load(Ordering::Relaxed) && TRIED.load(Ordering::Relaxed) + 30 <= now {
            TRIED.store(now, Ordering::Relaxed);
            MIC_ON.store(true, Ordering::Relaxed);
            std::thread::Builder::new().name("party-mic".into()).spawn(mic_loop).ok();
        } else if !on {
            MIC_ON.store(false, Ordering::Relaxed);
        }
        if on { f32::from_bits(MIC_LEVEL.load(Ordering::Relaxed)) } else { 0.0 }
    }

    #[allow(unsafe_code, reason = "JNI hands us the raw VM pointer")]
    fn mic_loop() {
        use std::sync::atomic::Ordering;
        let Some(app) = APP.get() else { return };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let read = mic_read(env);
            if read.is_err() {
                env.exception_clear();
            }
            Ok(())
        });
        MIC_ON.store(false, Ordering::Relaxed);
        MIC_LEVEL.store(0, Ordering::Relaxed);
    }

    fn mic_read(env: &mut jni::Env) -> jni::errors::Result<()> {
        use jni::objects::{JShortArray, JValue};
        use jni::{jni_sig, jni_str};
        use std::sync::atomic::Ordering;
        {
            // 16 kHz mono 16-bit from the plain microphone (source 1, mono 16, PCM 2).
            let n = 1600usize;
            let sig = jni_sig!("(IIIII)V");
            let args =
                [JValue::Int(1), JValue::Int(16_000), JValue::Int(16), JValue::Int(2), JValue::Int(n as i32 * 4)];
            let rec = env.new_object(jni_str!("android/media/AudioRecord"), sig, &args)?;
            env.call_method(&rec, jni_str!("startRecording"), jni_sig!("()V"), &[])?;
            let arr: JShortArray = env.new_short_array(n)?;
            let mut buf = vec![0i16; n];
            while MIC_ON.load(Ordering::Relaxed) {
                let args = [JValue::Object(&arr), JValue::Int(0), JValue::Int(n as i32)];
                let got = env.call_method(&rec, jni_str!("read"), jni_sig!("([SII)I"), &args)?.i()?;
                if got <= 0 {
                    break;
                }
                arr.get_region(env, 0, &mut buf)?;
                let take = &buf[..(got as usize).min(n)];
                let sum: f64 = take.iter().map(|&s| (f64::from(s) / 32_768.0).powi(2)).sum();
                MIC_LEVEL.store(((sum / take.len() as f64).sqrt() as f32).to_bits(), Ordering::Relaxed);
            }
            env.call_method(&rec, jni_str!("stop"), jni_sig!("()V"), &[])?;
            env.call_method(&rec, jni_str!("release"), jni_sig!("()V"), &[])?;
            Ok(())
        }
    }

    /// The device locale's country as two letters; empty where it names none.
    pub(crate) fn locale_country() -> String {
        use jni::objects::JString;
        use jni::{jni_sig, jni_str};
        let Some(app) = APP.get() else { return String::new() };
        stage(&app, |env, _| {
            let sig = jni_sig!("()Ljava/util/Locale;");
            let l = env.call_static_method(jni_str!("java/util/Locale"), jni_str!("getDefault"), sig, &[])?.l()?;
            let c = env.call_method(&l, jni_str!("getCountry"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            env.cast_local::<JString>(c)?.try_to_string(env)
        })
    }

    /// A country's English name from the platform's locale data, for services asked by name.
    pub(crate) fn country_name(code: &str) -> String {
        use jni::objects::{JString, JValue};
        use jni::{jni_sig, jni_str};
        let Some(app) = APP.get() else { return String::new() };
        stage(&app, |env, _| {
            let (none, cc, en) =
                (env.new_string("")?, env.new_string(code.to_uppercase().as_str())?, env.new_string("en")?);
            let sig = jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V");
            let place =
                env.new_object(jni_str!("java/util/Locale"), sig, &[JValue::Object(&none), JValue::Object(&cc)])?;
            let sig = jni_sig!("(Ljava/lang/String;)Ljava/util/Locale;");
            let english = env
                .call_static_method(
                    jni_str!("java/util/Locale"),
                    jni_str!("forLanguageTag"),
                    sig,
                    &[JValue::Object(&en)],
                )?
                .l()?;
            let sig = jni_sig!("(Ljava/util/Locale;)Ljava/lang/String;");
            let name = env.call_method(&place, jni_str!("getDisplayCountry"), sig, &[JValue::Object(&english)])?.l()?;
            env.cast_local::<JString>(name)?.try_to_string(env)
        })
    }

    pub(crate) fn keyboard_off(app: &AndroidApp) {
        use jni::{jni_sig, jni_str};
        stage(app, |env, activity| {
            env.call_method(activity, jni_str!("typeEnd"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }

    /// What the phone's keyboard did since last asked: the words, the chosen stretch's start and the caret (in
    /// characters), and whether its search key was pressed.
    pub(crate) fn keyboard_typed(app: &AndroidApp) -> Option<(String, usize, usize, bool)> {
        use jni::objects::JString;
        use jni::{jni_sig, jni_str};
        let said = stage(app, |env, activity| {
            let t = env.call_method(activity, jni_str!("typed"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            if t.is_null() {
                return Ok(String::new());
            }
            env.cast_local::<JString>(t)?.try_to_string(env)
        });
        let mut parts = said.splitn(4, '\u{1}');
        let (a, b, enter, text) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        Some((text.to_owned(), a.parse().ok()?, b.parse().ok()?, enter == "1"))
    }

    /// How the app's last run ended, as the system tells: killed for memory, crashed in native
    /// code, stopped by the user. A run that stopped with no word in the log says why here, at the next start.
    pub(crate) fn last_exit(app: &AndroidApp) -> Option<String> {
        use jni::objects::{JObject, JString, JValue};
        use jni::{jni_sig, jni_str};
        let said = stage(app, |env, activity| {
            let name = env.new_string("activity")?;
            let manager = env
                .call_method(
                    activity,
                    jni_str!("getSystemService"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                    &[JValue::Object(&name)],
                )?
                .l()?;
            let list = env
                .call_method(
                    &manager,
                    jni_str!("getHistoricalProcessExitReasons"),
                    jni_sig!("(Ljava/lang/String;II)Ljava/util/List;"),
                    &[JValue::Object(&JObject::null()), JValue::Int(0), JValue::Int(1)],
                )?
                .l()?;
            if env.call_method(&list, jni_str!("isEmpty"), jni_sig!("()Z"), &[])?.z()? {
                return Ok(String::new());
            }
            let info =
                env.call_method(&list, jni_str!("get"), jni_sig!("(I)Ljava/lang/Object;"), &[JValue::Int(0)])?.l()?;
            let reason = env.call_method(&info, jni_str!("getReason"), jni_sig!("()I"), &[])?.i()?;
            let importance = env.call_method(&info, jni_str!("getImportance"), jni_sig!("()I"), &[])?.i()?;
            let pss = env.call_method(&info, jni_str!("getPss"), jni_sig!("()J"), &[])?.j()?;
            let when = env.call_method(&info, jni_str!("getTimestamp"), jni_sig!("()J"), &[])?.j()?;
            let d = env.call_method(&info, jni_str!("getDescription"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            let description =
                if d.is_null() { String::new() } else { env.cast_local::<JString>(d)?.try_to_string(env)? };
            Ok(exit_words(reason, importance, pss, when, &description))
        });
        (!said.is_empty()).then_some(said)
    }

    /// [`last_exit`]'s line from what `ApplicationExitInfo` holds.
    fn exit_words(reason: i32, importance: i32, pss_kb: i64, when_ms: i64, description: &str) -> String {
        let why = match reason {
            1 => "it quit by itself",
            2 => "a signal ended it",
            3 => "the phone took its memory back",
            4 => "it crashed",
            5 => "it crashed in native code",
            6 => "it stopped answering",
            9 => "it used too much",
            10 | 11 => "the user stopped it",
            12 => "a part it needed ended",
            14 => "it was frozen",
            _ => "for another reason",
        };
        let seen = match importance {
            100 => "on screen",
            125 => "playing in the notification",
            ..=230 => "noticeable",
            _ => "in the background",
        };
        format!(
            "{why} ({reason}{}), {seen} ({importance}), {} MB in use, at {} s since 1970",
            if description.is_empty() { String::new() } else { format!(": {description}") },
            pss_kb >> 10,
            when_ms / 1000
        )
    }

    /// Lets the phone turn the app upright (`free`), as the player allows, or holds it on its side as the decks
    /// need; `locked`, the player stays as it is held. Android's codes: 13 as the phone's rotation setting
    /// allows, 14 held as it is, 6 either way on its side.
    pub(crate) fn orient(app: &AndroidApp, free: bool, locked: bool) {
        use jni::objects::JValue;
        use jni::{jni_sig, jni_str};
        let code = match (free, locked) {
            (false, _) => 6,
            (true, true) => 14,
            (true, false) => 13,
        };
        stage(app, |env, activity| {
            env.call_method(activity, jni_str!("setRequestedOrientation"), jni_sig!("(I)V"), &[JValue::Int(code)])
                .map(drop)
        });
    }

    /// The DJ asked to quit, so the window's end is the app's end.
    pub(crate) static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Closes the activity and its task, as Quit and Ctrl+Q ask; the process ends once it is gone.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    pub(crate) fn finish(app: &AndroidApp) {
        QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
        use jni::objects::JObject;
        use jni::{jni_sig, jni_str};
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let _ = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            env.call_method(&activity, jni_str!("finishAndRemoveTask"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }

    /// Whether the activity ends for good, as when the app is swiped away, and is not only made anew.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    pub(crate) fn finishing(app: &AndroidApp) -> bool {
        use jni::objects::JObject;
        use jni::{jni_sig, jni_str};
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<bool> {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            env.call_method(&activity, jni_str!("isFinishing"), jni_sig!("()Z"), &[])?.z()
        })
        .unwrap_or(false)
    }

    /// CI sets this property to a video ID to prove the token mint works on a
    /// real device; it starts after the first frame so its web view can't hold
    /// up the window.
    pub(crate) fn test_mint() {
        if let Some(video) = property(c"debug.djsugar.mint") {
            std::thread::spawn(move || crate::potoken::mint(&video, "", false));
        }
    }

    /// Whether `debug.djsugar.log` is set to 1, as a test run sets it to have the log written.
    pub(crate) fn told_to_log() -> bool {
        property(c"debug.djsugar.log").as_deref() == Some("1")
    }

    pub(crate) fn property(name: &std::ffi::CStr) -> Option<String> {
        #[allow(unsafe_code, reason = "a libc call present on every Android version")]
        unsafe extern "C" {
            fn __system_property_get(name: *const std::ffi::c_char, value: *mut std::ffi::c_char) -> i32;
        }
        let mut buf = [0u8; 92];
        #[allow(unsafe_code, reason = "the buffer is the documented 92 byte maximum")]
        let n = unsafe { __system_property_get(name.as_ptr(), buf.as_mut_ptr().cast()) };
        let len = usize::try_from(n).ok().filter(|&n| n > 0)?;
        Some(String::from_utf8_lossy(&buf[..len]).into_owned())
    }

    pub fn app() -> Option<AndroidApp> {
        APP.get()
    }

    /// Starts the app's activity `class` with string `extras`.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    pub fn start(class: &str, extras: &[(&str, &str)]) -> Result<(), String> {
        use jni::objects::{JObject, JValue};
        use jni::{jni_sig, jni_str};
        let app = app().ok_or("no app")?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
            let class = env.new_string(class)?;
            env.call_method(
                &intent,
                jni_str!("setClassName"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&activity), JValue::Object(&class)],
            )?;
            for (key, value) in extras {
                let (key, value) = (env.new_string(key)?, env.new_string(value)?);
                env.call_method(
                    &intent,
                    jni_str!("putExtra"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
                    &[JValue::Object(&key), JValue::Object(&value)],
                )?;
            }
            let r = env.call_method(
                &activity,
                jni_str!("startActivity"),
                jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&intent)],
            );
            if r.is_err() {
                env.exception_clear();
            }
            r.map(|_| ())
        })
        .map_err(|e| e.to_string())
    }

    /// Asks to read videos once they are turned on: the system hides a video lying beside a song from an app
    /// that may read only sound.
    pub fn permit_videos() {
        if let Some(app) = APP.get() {
            let _ = permit(&app, &["android.permission.READ_MEDIA_VIDEO"]);
        }
    }

    /// `Stage.trim`: the system runs short of memory at `level` (`ComponentCallbacks2`).
    #[allow(unsafe_code, reason = "Java looks this symbol up by name")]
    #[unsafe(no_mangle)]
    extern "system" fn Java_app_djsugar_Stage_trim(_: *mut std::ffi::c_void, _: *mut std::ffi::c_void, level: i32) {
        djsugar_engine::held::trim(level);
    }

    #[allow(unsafe_code, reason = "the activity glue looks this symbol up by name")]
    #[unsafe(no_mangle)]
    fn android_main(app: AndroidApp) {
        crate::stage("start");
        std::panic::set_hook(Box::new(|info| crate::diag(&format!("panicked: {info}"))));
        APP.set(app.clone());
        // The torch reaches the camera through this activity's VM.
        djsugar_light::home::torch::attach(app.vm_as_ptr(), app.activity_as_ptr());
        if let Some(dir) = app.internal_data_path() {
            djsugar_engine::cache::set_dir(dir.join("cache"));
            crate::store::set_dir(dir);
        }
        unpack_mappings(&app);
        // The music, and the Bluetooth controllers: those paired with the phone and those nearby.
        let wanted = [
            "android.permission.READ_MEDIA_AUDIO",
            "android.permission.BLUETOOTH_CONNECT",
            "android.permission.BLUETOOTH_SCAN",
        ];
        let _ = permit(&app, &wanted);
        sugar_net::youtube::set_po_token_source(crate::potoken::mint);
        crate::video_codecs();
        crate::stage("permissions");
        crate::droid::run(app, read);
    }
}

/// DJ Sugar draws its phone UI at 0.45 of Android's density; the same factor here
/// gives the same density of controls. Desktops draw at the system scale.
pub const UI_SCALE: f32 = if cfg!(target_os = "android") { 0.45 } else { 1.0 };

/// The density of a `surface` drawn into a window of `window` pixels at `dpi`: in proportion to their long sides,
/// so either turn of a stale size matches. An unread window (0 by 0) leaves `dpi` as it is.
#[cfg(any(target_os = "android", test))]
pub fn surface_dpi(dpi: u32, surface: (u32, u32), window: (u32, u32)) -> f32 {
    let (long, of) = (surface.0.max(surface.1), window.0.max(window.1));
    if long == 0 || of == 0 { dpi as f32 } else { dpi as f32 * long as f32 / of as f32 }
}

#[cfg(test)]
mod surface_dpi_tests {
    use super::surface_dpi;

    #[test]
    fn a_resolution_change_keeps_the_design_room() {
        // The S23 Ultra: 1080x2316 at 420 dpi, then the window's 1440x3088 at 560; the same room, only sharper.
        let room = |px: u32, dpi: f32| (px as f32 / dpi * 160.0).round();
        assert_eq!(
            room(1080, surface_dpi(560, (1080, 2316), (1440, 3088))),
            room(1440, surface_dpi(560, (1440, 3088), (1440, 3088)))
        );
    }

    #[test]
    fn same_room_at_any_resolution() {
        // An S23 Ultra at QHD+ (560 dpi) drawing a surface still at FHD+ size: 420 dpi, as FHD+ itself is.
        assert_eq!(surface_dpi(560, (1080, 2316), (1440, 3088)), 420.0);
        assert_eq!(surface_dpi(560, (1440, 3088), (1440, 3088)), 560.0);
        assert_eq!(surface_dpi(420, (1080, 2316), (1080, 2316)), 420.0);
        let room = |dpi: f32, w: u32| w as f32 / (dpi / 160.0);
        assert_eq!(room(surface_dpi(560, (1080, 2316), (1440, 3088)), 1080), room(560.0, 1440));
    }

    #[test]
    fn turned_or_unread() {
        assert_eq!(surface_dpi(420, (2316, 1080), (1080, 2316)), 420.0);
        assert_eq!(surface_dpi(320, (2560, 1600), (0, 0)), 320.0);
        assert_eq!(surface_dpi(320, (0, 0), (2560, 1600)), 320.0);
        // A foldable's inner screen or a tablet split in half keeps its density: the long side is the same.
        assert_eq!(surface_dpi(420, (1812, 2176), (1812, 2176)), 420.0);
    }
}
/// How much a desktop window larger than a 1080p screen's room grows the interface, in eighths so a drag-resize
/// only now and then rasterises the glyphs at a new size: never below the system's scale, at most 1.75.
pub fn room(pixels: (u32, u32), system: f32) -> f32 {
    let (w, h) = (pixels.0.max(pixels.1) as f32 / system, pixels.0.min(pixels.1) as f32 / system);
    let grow = (h / 1080.0).min(w / 1920.0).max(1.0).powf(0.75);
    ((grow * 8.0).floor() / 8.0).clamp(1.0, 1.75)
}

/// The time between two refreshes of a screen at `mhz` millihertz, none taken as faster than 240 Hz or slower than 30.
pub fn refresh_gap(mhz: Option<u32>) -> std::time::Duration {
    std::time::Duration::from_micros(1_000_000_000 / u64::from(mhz.unwrap_or(240_000).clamp(30_000, 240_000)))
}

/// The player's share of Android's density: near what the phone's own apps are drawn at.
const LISTEN_SCALE: f32 = if cfg!(target_os = "android") { 0.9 } else { 1.0 };

/// Where the app's own files are: where it is told, else beside the program, where a package puts them, or in the
/// source tree it was built from.
fn res_dir() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(told) = std::env::var_os("DJSUGAR_RES") {
            return told.into();
        }
        let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf));
        let packed = beside.iter().flat_map(|d| [d.clone(), d.join("../share/djsugar"), d.join("../Resources")]);
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../res");
        packed.into_iter().find(|d| d.join("samples").is_dir()).unwrap_or(source)
    })
}

pub fn read_dir_sample(name: &str) -> Option<Vec<u8>> {
    std::fs::read(res_dir().join("samples").join(name)).ok()
}

/// Which core the audio runs on and how fast, against the fastest core: Android may put it on a slow one.
fn core_speed(core: usize) -> String {
    let khz = |c: usize, f: &str| -> u64 {
        std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{c}/cpufreq/{f}"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    };
    let top = (0..16).map(|c| khz(c, "cpuinfo_max_freq")).max().unwrap_or(0);
    format!(
        "on core {core} at {} of its {} MHz (fastest core {} MHz); ",
        khz(core, "scaling_cur_freq") / 1000,
        khz(core, "cpuinfo_max_freq") / 1000,
        top / 1000
    )
}

/// A script's name, its letters as first and last of each run, and the files that may carry it.
type Script = (&'static str, &'static [(char, char)], &'static [&'static str]);

/// Scripts the app's font lacks: the letters each covers and the files of the system's that carry it on Android
/// (the names differ by release), Linux, macOS and Windows. Japanese, Chinese and Korean come last as the widest.
const SCRIPTS: [Script; 9] = [
    (
        "Georgian",
        &[('\u{10a0}', '\u{10ff}'), ('\u{1c90}', '\u{1cbf}'), ('\u{2d00}', '\u{2d2f}')],
        &[
            "/system/fonts/NotoSansGeorgian-VF.ttf",
            "/system/fonts/NotoSansGeorgian-Regular.otf",
            "/system/fonts/NotoSansGeorgian-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansGeorgian-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansGeorgian-Regular.ttf",
            "/System/Library/Fonts/Supplemental/Georgian MN.ttc",
            "C:\\Windows\\Fonts\\sylfaen.ttf",
        ],
    ),
    (
        "Armenian",
        &[('\u{0530}', '\u{058f}'), ('\u{fb13}', '\u{fb17}')],
        &[
            "/system/fonts/NotoSansArmenian-VF.ttf",
            "/system/fonts/NotoSansArmenian-Regular.otf",
            "/system/fonts/NotoSansArmenian-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansArmenian-Regular.ttf",
            "/System/Library/Fonts/Supplemental/Mshtakan.ttc",
            "C:\\Windows\\Fonts\\sylfaen.ttf",
        ],
    ),
    (
        "Hebrew",
        &[('\u{0590}', '\u{05ff}'), ('\u{fb1d}', '\u{fb4f}')],
        &[
            "/system/fonts/NotoSansHebrew-Regular.ttf",
            "/system/fonts/NotoSansHebrew-VF.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/ArialHB.ttc",
            "C:\\Windows\\Fonts\\arial.ttf",
        ],
    ),
    (
        "Arabic",
        &[('\u{0600}', '\u{06ff}'), ('\u{0750}', '\u{077f}'), ('\u{fb50}', '\u{fdff}'), ('\u{fe70}', '\u{feff}')],
        &[
            "/system/fonts/NotoNaskhArabic-Regular.ttf",
            "/system/fonts/NotoNaskhArabicUI-Regular.ttf",
            "/system/fonts/NotoSansArabic-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/GeezaPro.ttc",
            "C:\\Windows\\Fonts\\arial.ttf",
        ],
    ),
    (
        "Thai",
        &[('\u{0e00}', '\u{0e7f}')],
        &[
            "/system/fonts/NotoSansThai-Regular.ttf",
            "/system/fonts/NotoSansThai-VF.ttf",
            "/system/fonts/NotoSansThaiUI-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/truetype/tlwg/Garuda.ttf",
            "/System/Library/Fonts/Supplemental/Thonburi.ttc",
            "C:\\Windows\\Fonts\\tahoma.ttf",
        ],
    ),
    (
        "Devanagari",
        &[('\u{0900}', '\u{097f}'), ('\u{a8e0}', '\u{a8ff}')],
        &[
            "/system/fonts/NotoSansDevanagari-VF.ttf",
            "/system/fonts/NotoSansDevanagari-Regular.otf",
            "/system/fonts/NotoSansDevanagariUI-VF.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
            "/System/Library/Fonts/Supplemental/DevanagariMT.ttc",
            "C:\\Windows\\Fonts\\Nirmala.ttf",
        ],
    ),
    (
        "Bengali, Tamil and other Indic",
        &[('\u{0980}', '\u{0dff}')],
        &[
            "/system/fonts/NotoSansBengali-VF.ttf",
            "/system/fonts/NotoSansTamil-VF.ttf",
            "C:\\Windows\\Fonts\\Nirmala.ttf",
        ],
    ),
    (
        "symbols",
        &[('\u{2190}', '\u{2bff}'), ('\u{1f000}', '\u{1faff}')],
        &[
            "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf",
            "/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "C:\\Windows\\Fonts\\seguisym.ttf",
        ],
    ),
    (
        "Japanese, Chinese and Korean",
        &[
            ('\u{1100}', '\u{11ff}'),
            ('\u{2e80}', '\u{9fff}'),
            ('\u{ac00}', '\u{d7af}'),
            ('\u{f900}', '\u{faff}'),
            ('\u{ff00}', '\u{ffef}'),
        ],
        &[
            "/system/fonts/NotoSansCJK-Regular.ttc",
            "/system/fonts/NotoSansCJKjp-Regular.otf",
            "/system/fonts/DroidSansFallback.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/PingFang.ttc",
            "C:\\Windows\\Fonts\\YuGothR.ttc",
            "C:\\Windows\\Fonts\\msgothic.ttc",
        ],
    ),
];

/// The folders the system keeps its fonts in, looked through for a letter the table has no file for.
const FONT_FOLDERS: [&str; 5] =
    ["/system/fonts", "/usr/share/fonts", "/System/Library/Fonts", "/Library/Fonts", "C:\\Windows\\Fonts"];

/// A font of the system's that has `c`, for the painter's chain: by the script's own files first, else the first
/// font in the system's folders whose letters include it. Each block of 128 letters is looked for once, as one
/// script may lie in several fonts; what was found or not is kept, and said in the log once.
pub(crate) fn spare_font(c: char) -> Option<&'static [u8]> {
    use std::collections::HashMap;
    type Known = HashMap<u32, Option<&'static [u8]>>;
    static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);
    // Marks that show nothing (direction isolates and marks, joiners, the byte order mark) are in no font worth a
    // look: going through every system font for one froze the screen 117 ms.
    if matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
        return None;
    }
    let script = SCRIPTS.iter().position(|(_, ranges, _)| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&c)));
    let key = u32::from(c) >> 7;
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(&got) = known.get(&key) {
        return got.filter(|data| sugar_ui::has_letter(data, c));
    }
    let began = std::time::Instant::now();
    let name = script.map_or_else(|| format!("letters near U+{:04X}", u32::from(c)), |n| SCRIPTS[n].0.to_owned());
    let having = |place: &&str| {
        let data = mapped(place)?;
        if sugar_ui::has_letter(data, c) {
            return Some(((*place).to_owned(), data));
        }
        let_go(data);
        None
    };
    let found = script.and_then(|n| SCRIPTS[n].2.iter().find_map(having)).or_else(|| searched(c));
    match &found {
        Some((place, data)) => log::note(&format!(
            "{name} is drawn from {place}, {} KB, found in {} ms",
            data.len() / 1024,
            began.elapsed().as_millis()
        )),
        None => log::note(&format!(
            "no font of the system's has {name}, so they show as boxes (looked for {} ms)",
            began.elapsed().as_millis()
        )),
    }
    let got = found.map(|(_, data)| data);
    known.insert(key, got);
    got
}

/// The first font in the system's folders, two levels deep, whose letters include `c`, each file mapped only to
/// read its table of letters.
fn searched(c: char) -> Option<(String, &'static [u8])> {
    if cfg!(not(unix)) {
        return None;
    }
    let mut dirs: Vec<std::path::PathBuf> = FONT_FOLDERS.iter().map(std::path::PathBuf::from).collect();
    let mut depth = 0;
    while !dirs.is_empty() && depth < 3 {
        let mut next = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                let font = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
                match font.as_deref() {
                    Some("ttf" | "otf" | "ttc") => {
                        let place = path.to_string_lossy().into_owned();
                        match mapped(&place) {
                            Some(data) if sugar_ui::has_letter(data, c) => return Some((place, data)),
                            Some(data) => let_go(data),
                            None => {}
                        }
                    }
                    _ if path.is_dir() => next.push(path),
                    _ => {}
                }
            }
        }
        dirs = next;
        depth += 1;
    }
    None
}

/// The file at `path` mapped into memory for good: read whole, the 31 MB CJK font held the frame that first
/// needed it for a tenth of a second, and took that much memory for the few letters drawn.
#[cfg(unix)]
fn mapped(path: &str) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok().filter(|&n| n > 0)?;
    // SAFETY: a read-only private mapping of a whole file the system does not change; it is never unmapped, so
    // the slice lives as long as the app.
    #[allow(unsafe_code, reason = "mmap is how a file is had without reading it")]
    unsafe {
        let at = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0);
        (at != libc::MAP_FAILED).then(|| std::slice::from_raw_parts(at.cast::<u8>(), len))
    }
}

#[cfg(not(unix))]
fn mapped(path: &str) -> Option<&'static [u8]> {
    std::fs::read(path).ok().map(|d| &*d.leak())
}

/// Gives back a font `mapped` that is not to be used after all, so a search through many keeps none of them.
#[cfg(unix)]
fn let_go(data: &'static [u8]) {
    // SAFETY: `data` is a whole mapping made by `mapped` and handed to no one else; it is not touched again.
    #[allow(unsafe_code, reason = "a mapping is given back with munmap")]
    unsafe {
        libc::munmap(data.as_ptr().cast_mut().cast(), data.len());
    }
}

#[cfg(not(unix))]
fn let_go(data: &'static [u8]) {
    // Read whole off unix: what was read stays until the app ends, so the folder search is not run there.
    let _ = data;
}

/// Whether the phone may turn upright for the view shown: only Listen lays itself out for it; every other mode,
/// Games with karaoke and Extra too, turns the phone on its side.
fn may_stand(s: &State) -> bool {
    !s.mini && s.view == state::View::Lib
}

/// The device scale a page is drawn at: the upright page (the player) shares the phone's own larger
/// density, so long as the short side keeps room for a page; a tablet or desktop window keeps its bar's room.
pub(crate) fn page_device(s: &State, device: f32, boost: f32, pixels: (u32, u32)) -> f32 {
    let wide = pixels.0 as f32 / device >= 1100.0;
    if may_stand(s) && !wide {
        let short = pixels.0.min(pixels.1) as f32;
        (device * boost).min(short / 380.0).max(device)
    } else {
        device
    }
}

#[cfg(test)]
mod spare_tests {
    /// Whatever the machine carries, a font handed over has the letter asked for, and asking again gives the same.
    #[test]
    fn a_font_found_for_a_letter_has_it() {
        for c in ['\u{10d0}', '\u{05d0}', '\u{0627}', '\u{0e01}', '\u{3042}', '\u{1f600}', '\u{0915}'] {
            if let Some(data) = super::spare_font(c) {
                assert!(sugar_ui::has_letter(data, c), "U+{:04X}", u32::from(c));
            }
            assert_eq!(super::spare_font(c).map(<[u8]>::len), super::spare_font(c).map(<[u8]>::len));
        }
    }
}

#[cfg(test)]
mod held_tests {
    #[test]
    fn a_stalled_picture_is_told_with_what_the_app_holds() {
        let status = "Name:\tandroid_main\nVmPTE:\t   18432 kB\nVmRSS:\t 2621440 kB\nRssAnon:\t 2097152 kB\n\
                      RssFile:\t  524288 kB\nThreads:\t97\n";
        assert_eq!(
            super::held_memory(status).as_deref(),
            Some("2560 MB (2048 MB its own, 512 MB of files) in 18432 kB of page tables")
        );
        assert_eq!(super::held_memory("Name:\tx\n"), None, "a kernel that says none of it is told nothing");
    }
}

#[cfg(test)]
mod fit_tests {
    use super::{refresh_gap, room};

    /// Each screen's drawn scale (system times room) and the pixels of 13 px text and a 32 px control on it.
    #[test]
    fn scale_fits_each_screen() {
        let screens = [
            ("1366x768 laptop", (1366, 768), 1.0, 1.0, 1.0),
            ("1080p", (1920, 1080), 1.0, 1.0, 1.0),
            ("1440p", (2560, 1440), 1.0, 1.125, 1.25),
            ("4K at 100%", (3840, 2160), 1.0, 1.625, 1.75),
            ("4K at 200%", (3840, 2160), 2.0, 2.0, 2.0),
            ("3440x1440 ultrawide", (3440, 1440), 1.0, 1.125, 1.25),
            ("2560x1600 tablet at 200%", (2560, 1600), 2.0, 2.0, 2.0),
            ("1280x800 window", (1280, 800), 1.0, 1.0, 1.0),
        ];
        for (name, px, system, low, high) in screens {
            let scale = system * room(px, system);
            assert!((low..=high).contains(&scale), "{name}: {scale}");
            let (text, control) = (13.0 * scale, 32.0 * scale);
            assert!(text >= 13.0 && control >= 32.0, "{name}");
            assert!(control * 12.0 <= px.1 as f32, "{name}: a dozen rows of controls fit the height");
        }
        assert_eq!(room((0, 0), 1.0), 1.0);
    }

    #[test]
    fn room_moves_in_eighths_during_a_drag() {
        let steps: std::collections::BTreeSet<u32> =
            (1920..=3840).map(|w| (room((w, w * 9 / 16), 1.0) * 8.0) as u32).collect();
        assert!(steps.len() <= 6, "{steps:?}");
    }

    /// Frames asked in one second of a made-up clock follow the screen's rate as it changes.
    #[test]
    fn pacing_follows_the_rate() {
        for hz in [60, 144, 120] {
            let gap = refresh_gap(Some(hz * 1000));
            let mut t = std::time::Duration::ZERO;
            let mut frames = 0_u32;
            while t < std::time::Duration::from_secs(1) {
                t += gap;
                frames += 1;
            }
            assert!(frames.abs_diff(hz) <= 1, "{hz} Hz: {frames}");
        }
        assert_eq!(refresh_gap(None), refresh_gap(Some(240_000)));
    }
}

#[cfg(test)]
mod stand_tests {
    use crate::state::{State, View};

    /// Listen and Games are laid out for the tall shape; every other mode turns the phone.
    #[test]
    fn the_phone_stands_for_listen_only() {
        let mut s = State::new(None, |_| None, None, 48_000);
        for (view, stands) in [
            (View::Lib, true),
            (View::Games, false),
            (View::Extra, false),
            (View::Dj, false),
            (View::Wave, false),
            (View::Fx, false),
            (View::Stream, false),
            (View::Ctl, false),
            (View::Prepare, false),
            (View::Light, false),
            (View::Create, false),
        ] {
            s.view = view;
            assert_eq!(super::may_stand(&s), stands, "{view:?}");
        }
        s.view = View::Lib;
        s.mini = true;
        assert!(!super::may_stand(&s), "the mini player keeps the window as it is");
    }
}

#[cfg(test)]
mod keyboard_tests {
    /// The word the phone's keyboard is forming is let go in the app's field only where the keyboard is started
    /// afresh: let go under a keyboard that goes on forming it, letters came twice and delete took nothing away.
    #[test]
    fn the_word_being_formed_is_let_go_only_with_the_keyboard_started_afresh() {
        let stage = include_str!("../../../platform/android/java/app/djsugar/Stage.java");
        let lets_go: Vec<&str> = stage.lines().filter(|l| l.contains("removeComposingSpans")).map(str::trim).collect();
        assert!(!lets_go.is_empty(), "Stage.java no longer lets the word go at all");
        for line in &lets_go {
            assert!(line.starts_with("if (restart)"), "let go with the keyboard told nothing: {line}");
        }
        assert!(stage.contains("boolean restart = open || !same || lost;"), "every restart lets the word go");
        let told = stage.split("k.updateSelection(").nth(1).expect("the keyboard is told the caret");
        let told = &told[..told.find(';').unwrap_or(told.len())];
        assert!(told.contains("getComposingSpanStart"), "the keyboard is told where its word still is: {told}");
    }
}

#[cfg(test)]
mod build_tests {
    /// The library starts on every 64-bit Arm phone: on Armv8.0 cores (Cortex-A53/A73, as in the Snapdragon 680)
    /// an instruction of a later version, such as `ldapr` of `rcpc`, stopped the app as it opened.
    #[test]
    fn the_android_build_asks_for_no_cpu_features_past_armv8_0() {
        let config = include_str!("../../../.cargo/config.toml");
        for line in config.lines().filter(|l| !l.trim_start().starts_with('#')) {
            for later in ["+dotprod", "+fp16", "+rcpc", "+lse", "+i8mm", "target-cpu"] {
                assert!(!line.contains(later), "{later} in .cargo/config.toml: {line}");
            }
        }
    }
}
