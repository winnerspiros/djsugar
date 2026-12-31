//! Renders every view at phone, tablet, DeX and desktop sizes, drives typing and
//! focus loss, checks each control is on screen and big enough to touch, and
//! writes the frames as PNG to the directory given, for CI to keep.

use std::path::{Path, PathBuf};

use djsugar::{Key, Mods, Ui, read_dir_sample};
use sugar_ui::Renderer;

/// Physical pixels and the scale the app draws at there: phones use 0.45 of
/// their density like DJ Sugar does, desktops their own scale.
const SIZES: [(&str, u32, u32, f32); 7] = [
    ("phone-portrait", 1080, 2400, 2.625 * 0.45),
    ("small-portrait", 720, 1600, 2.0 * 0.45),
    ("phone-landscape", 2400, 1080, 2.625 * 0.45),
    ("tablet-portrait", 1600, 2560, 2.0 * 0.45),
    ("dex-window", 1536, 1050, 1.5 * 0.45),
    ("laptop", 1280, 800, 1.0),
    ("desktop", 1920, 1080, 1.0),
];
/// The console's own: phones lying down at 800x360 and 915x412, and a desktop.
const LIGHT_SIZES: [(&str, u32, u32, f32); 3] =
    [("lx-phone", 2400, 1080, 3.0), ("lx-phone-big", 2400, 1080, 2400.0 / 915.0), ("lx-desktop", 1920, 1080, 1.0)];
const TOOLBAR: [&str; 7] = ["Browse(0)", "Browse(1)", "ToggleFx", "ToggleSamplers", "AutoDj", "Record", "SearchFocus"];
const FRAMES: u32 = 30;
const VIEWS: [&str; 10] = ["DJ", "WAVE", "LIB", "FX", "STREAM", "CTL", "PREP", "LIGHT", "CREATE", "GAMES"];

/// Every page of the lighting console, with every fixture picked and lit so the programmer shows.
fn light_pages(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    if !ui.tap("View(Light)") {
        ui.key(Key::Char('8'), Mods { ctrl: true, alt: true, shift: false, meta: false });
    }
    ui.render(r);
    ui.tap("Light(Console)");
    ui.render(r);
    if !ui.tap("Light(Group(0))") {
        return;
    }
    ui.tap("Light(Level(75))");
    let pages = [
        ("program", 2),
        ("pools", 4),
        ("fx", 5),
        ("cues", 6),
        ("exec", 7),
        ("busk", 8),
        ("sheet", 9),
        ("stage", 3),
        ("setup", 1),
    ];
    for (page, id) in pages {
        let tab = format!("Light(Page({id}))");
        // A short screen picks pages from the menu.
        let mut found = ui.tap(&tab);
        if !found && ui.tap("Light(Menu)") {
            ui.render(r);
            found = ui.tap(&tab);
        }
        if !found {
            faults.push(format!("{name}: no lighting page {page}"));
            continue;
        }
        ui.render(r);
        ui.render(r);
        let (pw, ph) = r.size();
        let (lw, lh) = (pw as f32 / ui.scale(), ph as f32 / ui.scale());
        for (t, [x, y, tw, th]) in ui.targets().into_iter().filter(|(t, _)| t.starts_with("Light(")) {
            if x < -0.5 || y < -0.5 || x + tw > lw + 0.5 || y + th > lh + 0.5 || tw < 47.5 || th < 47.5 {
                faults.push(format!("{name} LIGHT {page}: {t} at {x:.0},{y:.0} {tw:.0}x{th:.0}"));
            }
        }
        save(r, &out.join(format!("{name}-light-{page}.png")));
    }
    ui.tap("Light(Perform(false))");
}

/// Wide windows: the Beat FX under the mixer, the top bar's menus, and the History tab and the filters of the
/// browser.
/// The sampler's strength, volume and delay, and the stems layer's levels, on the decks.
fn sound_controls(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    // The sampler's strength, volume and delay under its pads, on the decks.
    ui.tap("View(Dj)");
    ui.render(r);
    if ui.tap("Mode(0, Samples)") {
        ui.render(r);
        for k in 0..3 {
            if !ui.targets().iter().any(|(t, _)| *t == format!("SampleSet({k})")) {
                faults.push(format!("{name}: the sampler pads show no SampleSet({k})"));
            }
        }
        save(r, &out.join(format!("{name}-sample-controls.png")));
    } else {
        faults.push(format!("{name}: the decks show no SAMPLES pads"));
    }
    // The pads' stems layer, the bass slid down to part strength.
    if ui.tap("Mode(0, Stems)") {
        ui.render(r);
        if let Some((_, [x, y, w, h])) = ui.targets().into_iter().find(|(t, _)| t == "Pad(0, 1)") {
            let (x, y) = ((x + w * 0.5) * ui.scale(), (y + h * 0.5) * ui.scale());
            ui.pointer_down(7, x, y);
            for k in 1..=6 {
                ui.pointer_move(7, x, y + k as f32 * 8.0 * ui.scale());
            }
            ui.pointer_up(7, y + 48.0 * ui.scale());
        } else {
            faults.push(format!("{name}: the stems layer has no bass pad"));
        }
        ui.render(r);
        save(r, &out.join(format!("{name}-stems.png")));
        ui.tap("Mode(0, Cues)");
    }
    ui.tap("View(Lib)");
    ui.render(r);
}

fn wide_bars(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    ui.tap("View(Dj)");
    ui.render(r);
    let fx = !ui.targets().iter().any(|(t, _)| t == "BeatFxName");
    if fx {
        ui.tap("ToggleFx");
        ui.render(r);
    }
    // Every effect slot shows its strength, volume and delay.
    let has = |ui: &Ui, t: &str| ui.targets().iter().any(|(n, _)| n == t);
    if has(ui, "FxMeta(0, 0)") {
        for t in ["FxLevel(0, 0)", "FxDelay(0, 0)"] {
            if !has(ui, t) {
                faults.push(format!("{name}: an effect slot has no {t}"));
            }
        }
        save(r, &out.join(format!("{name}-fx-slots.png")));
    }
    if ui.tap("BeatFxName") {
        ui.render(r);
        ui.tap("Submenu(0)");
        ui.render(r);
        save(r, &out.join(format!("{name}-beatfx-list.png")));
        if !ui.tap("BeatFxPick(1)") {
            faults.push(format!("{name}: the Beat FX has no effect list"));
        }
        ui.render(r);
        ui.tap("BeatFxRoute(1)");
        ui.render(r);
        ui.tap("BeatFxOn");
        ui.render(r);
        save(r, &out.join(format!("{name}-beatfx.png")));
        ui.tap("BeatFxOn");
        ui.render(r);
        ui.tap("BeatFxRoute(3)");
        ui.render(r);
    } else {
        faults.push(format!("{name}: no Beat FX"));
    }
    let roomy = ui.targets().iter().any(|(t, r)| t == "Prefs(0)" && r[0] + r[2] >= 1400.0);
    for (n, shot) in [(0, "wave-look"), (1, "mic-menu"), (2, "master-menu")] {
        if ui.tap(&format!("BarMenu({n})")) {
            ui.render(r);
            save(r, &out.join(format!("{name}-{shot}.png")));
            ui.tap("PrefsClose");
        } else if n == 1 || roomy {
            // Below that the six modes take the room of the meter and the waveforms' look (both in settings).
            faults.push(format!("{name}: no {shot} in the top bar"));
        }
        ui.render(r);
    }
    if ui.tap("ToggleFilters") {
        ui.render(r);
        if !ui.targets().iter().any(|(t, _)| t == "Filter(0)") {
            faults.push(format!("{name}: the Filter button shows no chips"));
        }
        ui.tap("ToggleFilters");
    } else {
        faults.push(format!("{name}: the list has no Filter button"));
    }
    ui.render(r);
    if ui.tap("ListsTab(1)") {
        ui.render(r);
        save(r, &out.join(format!("{name}-history.png")));
        ui.tap("ListsTab(0)");
    } else {
        faults.push(format!("{name}: the lists column has no History tab"));
    }
    ui.render(r);
    if fx {
        ui.tap("ToggleFx");
        ui.render(r);
    }
}

/// Upright the player has no bar of modes, and Perform's panes show only in Perform: the way to the decks
/// leads back to them, and so to `tab`.
fn via_decks(ui: &mut Ui, r: &mut Renderer<'_>, tab: &str) -> bool {
    ui.tap("ListenTab(0)");
    ui.render(r);
    ui.tap("View(Dj)");
    ui.render(r);
    ui.tap(tab)
}

/// Frames drawn until a page's opening has run its course.
fn settle(ui: &mut Ui, r: &mut Renderer<'_>) {
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        ui.render(r);
    }
}

/// A loud skin for both parts, zipped as a `.djsskin` into the folder for `part`.
fn loud_skin(data: &Path, part: &str) -> String {
    let dir = data.join("skins").join(if part == "player" { "player" } else { "dj" });
    std::fs::create_dir_all(&dir).expect("skins dir");
    let text = format!(
        "format = 1\nname = Loud {part}\npart = {part}\n[{part}]\ncorner_radius = 2\nline_weight = 2\n\
         font_scale = 1.1\nbackground = #1b0b33\nwell = #12062a\npanel = #2d1257\ncontrol = #3b1a70\n\
         raised = #4a2288\nborder = #ffe14d\nseparator = #7a3ccf\ntext = #fffbe6\naccent = #00e5ff\n\
         deck.a = #ffe14d\ndeck.b = #ff3d81\nsoft = #f0d9ff\n"
    );
    let txt = dir.join("skin.txt");
    std::fs::write(&txt, text).expect("skin text");
    let name = format!("loud-{part}.djsskin");
    let made = std::process::Command::new("zip").current_dir(&dir).args(["-qj", &name, "skin.txt"]).status();
    assert!(made.is_ok_and(|s| s.success()), "zip makes the loud skin");
    let _ = std::fs::remove_file(txt);
    name
}

/// The Streaming page on a desktop and an upright phone, with both shipped service mods installed: its top, its
/// mods, and the window a mod's key is typed in.
fn services(out: &Path) {
    let mods = out.join("data").join("mods");
    std::fs::create_dir_all(&mods).expect("mods dir");
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../res/mods");
    for id in ["ccmixter", "jamendo"] {
        let name = mods.join(format!("{id}.djsmod"));
        let mut zip = std::process::Command::new("zip");
        let made = zip.current_dir(shipped.join(id)).arg("-qj").arg(&name).args(["mod.txt", "service.txt"]).status();
        assert!(made.is_ok_and(|s| s.success()), "zip packs the {id} mod");
    }
    for (name, w, h, scale) in [("desktop", 1920, 1080, 1.0), ("phone", 1080, 2316, 2.625 * 0.45)] {
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        let mut ui = Ui::new(read_dir_sample);
        ui.resize(w, h, scale);
        ui.render(&mut r);
        for tap in ["AppMenu", "Submenu(1)", "Prefs(0)", "Prefs(10)"] {
            ui.tap(tap);
            settle(&mut ui, &mut r);
        }
        save(&r, &out.join(format!("streaming-{name}.png")));
        ui.drag("PrefsScroll", 0.0, -6000.0);
        settle(&mut ui, &mut r);
        save(&r, &out.join(format!("streaming-{name}-mods.png")));
        let keyed = ui.targets().iter().any(|(t, _)| t.starts_with("ModKey("));
        assert!(keyed, "{name}: the Jamendo mod offers its key field");
        ui.tap("ModKey(1)");
        settle(&mut ui, &mut r);
        save(&r, &out.join(format!("streaming-{name}-key.png")));
    }
}

/// The decks and the player on a desktop and a phone in each skin, and the Appearance and My Files pages.
fn skins(out: &Path) {
    let data = out.join("data");
    let looks = [
        ("default", "default".to_string(), "default".to_string()),
        ("oled", "oled".into(), "oled".into()),
        ("donut", "donut".into(), "donut".into()),
        ("loud", loud_skin(&data, "dj"), loud_skin(&data, "player")),
    ];
    let screens = [
        ("desktop", 1920, 1080, 1.0),
        ("laptop", 1366, 768, 1.0),
        ("phone", 2316, 1080, 2.625 * 0.45),
        ("phone-upright", 1080, 2316, 2.625 * 0.45),
    ];
    for (look, dj, player) in &looks {
        std::fs::write(data.join("skins/chosen.txt"), format!("dj = {dj}\nplayer = {player}\n")).expect("chosen");
        for (name, w, h, scale) in screens {
            let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
            // Each window here is a fresh launch, not one after a crash in the skin.
            let _ = std::fs::remove_file(data.join("skins/.wearing"));
            let mut ui = Ui::new(read_dir_sample);
            if w < h {
                ui.listen_boost = 2.0;
            }
            ui.resize(w, h, scale);
            ui.render(&mut r);
            let views: &[(&str, &str)] =
                if w < h { &[("View(Lib)", "player")] } else { &[("View(Dj)", "dj"), ("View(Lib)", "player")] };
            for &(tab, view) in views {
                if !ui.tap(tab) {
                    via_decks(&mut ui, &mut r, tab);
                }
                for _ in 0..12 {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    ui.render(&mut r);
                }
                save(&r, &out.join(format!("skin-{look}-{name}-{view}.png")));
            }
            if name != "phone-upright" {
                ui.tap("View(Dj)");
                ui.render(&mut r);
            }
            ui.key(Key::Escape, Mods::default());
            for (tap, shot) in [
                ("AppMenu", ""),
                ("Prefs(0)", ""),
                ("Prefs(7)", "appearance"),
                ("SkinPick(0)", "appearance-menu"),
                ("PrefsClose", ""),
            ] {
                ui.tap(tap);
                settle(&mut ui, &mut r);
                if !shot.is_empty() {
                    save(&r, &out.join(format!("skin-{look}-{name}-{shot}.png")));
                }
            }
            ui.drag("PrefsScroll", 0.0, -4000.0);
            settle(&mut ui, &mut r);
            save(&r, &out.join(format!("skin-{look}-{name}-appearance-end.png")));
            ui.tap("Prefs(5)");
            settle(&mut ui, &mut r);
            ui.drag("PrefsScroll", 0.0, -4000.0);
            settle(&mut ui, &mut r);
            save(&r, &out.join(format!("skin-{look}-{name}-myfiles.png")));
        }
    }
}

fn save(r: &Renderer<'_>, path: &Path) {
    r.read(|p| {
        let mut rgba = Vec::with_capacity((p.width * p.height * 4) as usize);
        for row in p.bytes.chunks(p.stride).take(p.height as usize) {
            for px in row[..p.width as usize * 4].as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        let file = std::io::BufWriter::new(std::fs::File::create(path).expect("create png"));
        let mut enc = png::Encoder::new(file, p.width, p.height);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().and_then(|mut w| w.write_image_data(&rgba)).expect("write png");
    });
}

/// The decks and the player at each screen, halved until no wider than 1280 so the pictures stay small.
fn fit(out: &Path) {
    let screens = [
        ("1366x768", 1366, 768, 1.0),
        ("1920x1080", 1920, 1080, 1.0),
        ("3840x2160-at-1", 3840, 2160, 1.0),
        ("3840x2160-at-2", 3840, 2160, 2.0),
        ("3440x1440", 3440, 1440, 1.0),
        ("1080x2316-phone", 1080, 2316, 2.625 * 0.45),
    ];
    for (name, w, h, scale) in screens {
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        played(&out.join("data"));
        let mut ui = Ui::new(read_dir_sample);
        if scale < 1.0 || w < h {
            ui.listen_boost = 2.0;
        }
        ui.resize(w, h, scale);
        for (n, view) in [(1, "dj"), (3, "player")] {
            let tab = if n == 1 { "View(Dj)" } else { "View(Lib)" };
            if w as f32 / scale >= 1100.0 {
                ui.key(Key::Char(char::from(b'0' + n)), Mods { ctrl: true, alt: true, shift: false, meta: false });
            } else if !ui.tap(tab) {
                via_decks(&mut ui, &mut r, tab);
            }
            for _ in 0..12 {
                std::thread::sleep(std::time::Duration::from_millis(40));
                ui.render(&mut r);
            }
            save_small(&r, &out.join(format!("{name}-{view}.png")));
        }
    }
}

/// The decks with both pad grids on FX, each box an effect, one box on each deck playing.
fn fx_pads(out: &Path) {
    let screens = [
        ("fxpads-desktop", 1920, 1080, 1.0),
        ("fxpads-phone-landscape", 2400, 1080, 2.625 * 0.45),
        ("fxpads-phone", 1080, 2400, 2.625 * 0.45),
    ];
    for (name, w, h, scale) in screens {
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        let mut ui = Ui::new(read_dir_sample);
        ui.resize(w, h, scale);
        ui.render(&mut r);
        if !ui.tap("View(Dj)") {
            via_decks(&mut ui, &mut r, "View(Dj)");
        }
        ui.render(&mut r);
        for d in 0..2 {
            ui.tap(&format!("Mode({d}, Fx)"));
            ui.render(&mut r);
        }
        let played = ui.tap("Pad(0, 0)") as u8 + ui.tap("Pad(1, 5)") as u8;
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui.render(&mut r);
        }
        println!("{name}: {played} boxes tapped");
        save(&r, &out.join(format!("{name}.png")));
    }
}

/// The About page, opened from the app menu, on a landscape phone and a desktop.
fn about(out: &Path) {
    for (name, w, h, scale) in [("about-phone", 2400, 1080, 2.625 * 0.45), ("about-desktop", 1920, 1080, 1.0)] {
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        let mut ui = Ui::new(read_dir_sample);
        ui.resize(w, h, scale);
        ui.render(&mut r);
        ui.tap("View(Dj)");
        ui.render(&mut r);
        ui.key(Key::Escape, Mods::default());
        for tap in ["AppMenu", "Submenu(1)", "Prefs(0)", "Prefs(11)"] {
            ui.tap(tap);
            settle(&mut ui, &mut r);
        }
        save(&r, &out.join(format!("{name}.png")));
    }
}

/// The equalizer's sheet over the player's home, a preset picked and settled, upright on a phone and on a desktop.
fn equalizer(out: &Path) {
    for (name, w, h, scale) in [("eq-phone", 1080, 2400, 2.625 * 0.45), ("eq-desktop", 1920, 1080, 1.0)] {
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        let mut ui = Ui::new(read_dir_sample);
        ui.resize(w, h, scale);
        ui.render(&mut r);
        if !ui.tap("View(Lib)") {
            via_decks(&mut ui, &mut r, "View(Lib)");
        }
        ui.render(&mut r);
        ui.tap("ListenTab(0)");
        ui.render(&mut r);
        assert!(ui.tap("Eq(Open)"), "{name}: no equalizer button on the player's home");
        ui.render(&mut r);
        ui.tap("Eq(Preset(7))");
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui.render(&mut r);
        }
        save(&r, &out.join(format!("{name}.png")));
    }
}

/// The Lighting tab on a landscape phone and a desktop: the setup pages, then the show with each pad bank.
fn lighting(out: &Path) {
    for (name, w, h) in [("light-phone", 915, 412), ("light-desktop", 1920, 1080)] {
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        let mut ui = Ui::new(read_dir_sample);
        ui.resize(w, h, 1.0);
        ui.render(&mut r);
        assert!(ui.tap("View(Light)"), "{name}: no Lighting tab");
        let pages = ["interfaces", "lamps", "fixtures", "patch", "stage", "settings"];
        for (n, page) in pages.iter().enumerate() {
            ui.tap(&format!("Light(Page({n}))"));
            for _ in 0..12 {
                ui.render(&mut r);
            }
            save(&r, &out.join(format!("{name}-setup-{page}.png")));
        }
        ui.tap("Light(Perform(true))");
        for (n, bank) in ["loops", "colour", "move"].iter().enumerate() {
            ui.tap(&format!("Light(Bank({n}))"));
            ui.tap("Light(Hue(4))");
            for _ in 0..12 {
                ui.render(&mut r);
            }
            save(&r, &out.join(format!("{name}-perform-{bank}.png")));
        }
    }
}

fn save_small(r: &Renderer<'_>, path: &Path) {
    r.read(|p| {
        let step = (p.width as usize).div_ceil(1280);
        let (w, h) = (p.width as usize / step, p.height as usize / step);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            let row = &p.bytes[y * step * p.stride..];
            for x in 0..w {
                let px = &row[x * step * 4..];
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        let file = std::io::BufWriter::new(std::fs::File::create(path).expect("create png"));
        let mut enc = png::Encoder::new(file, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header().and_then(|mut wr| wr.write_image_data(&rgb)).expect("write png");
    });
}

fn pixels(r: &Renderer<'_>) -> Vec<u8> {
    let mut v = Vec::new();
    r.read(|p| v.extend_from_slice(p.bytes));
    v
}

/// Ten seconds of 440 Hz, so the library always has a track to hold.
fn tone(path: &std::path::Path) {
    let rate = 44_100u32;
    let data: Vec<u8> = (0..rate * 10)
        .flat_map(|i| {
            ((((i as f32) * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 8000.0) as i16).to_le_bytes()
        })
        .collect();
    let mut f = Vec::with_capacity(44 + data.len());
    f.extend_from_slice(b"RIFF");
    f.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    f.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 0x0001_0001, rate, rate * 2, 0x0010_0002] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(b"data");
    f.extend_from_slice(&(data.len() as u32).to_le_bytes());
    f.extend_from_slice(&data);
    std::fs::write(path, f).expect("tone");
}

/// A 64 by 64 cover beside the tone: a pink to blue sweep with a light disc in the middle.
fn cover(path: &std::path::Path) {
    let n = 64u32;
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as i32 - 32, y as i32 - 32);
            let disc = dx * dx + dy * dy < 14 * 14;
            let t = (x + y) * 255 / (2 * n);
            px.extend_from_slice(&if disc {
                [240, 240, 245, 255]
            } else {
                [255 - t as u8, 40, 120 + t as u8 / 2, 255]
            });
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).expect("cover"));
    let mut enc = png::Encoder::new(file, n, n);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header().and_then(|mut w| w.write_image_data(&px)).expect("cover");
}

/// A history to show: the tone played this evening and before, and songs since gone from the library.
fn played(data: &Path) {
    let Some(music) = std::env::var_os("DJSUGAR_MUSIC") else { return };
    let tone = PathBuf::from(music).join("Shots - Tone.wav");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (hour, day) = (3600, 86_400);
    let tone = tone.to_string_lossy();
    let plays = [
        (now - 9 * day, "D", "/gone/a.mp3", "Night Drive", "Lumen"),
        (now - day - 2 * hour, "P", "/gone/b.mp3", "Glass Hours", "Mira Vale"),
        (now - day - 2 * hour + 240, "P", &*tone, "Tone", "Shots"),
        (now - 5 * hour, "D", "/gone/c.mp3", "Warehouse 4AM", "Okto"),
        (now - 5 * hour + 300, "D", &*tone, "Tone", "Shots"),
        (now - 1500, "P", "/gone/b.mp3", "Glass Hours", "Mira Vale"),
        (now - 900, "P", &*tone, "Tone", "Shots"),
        (now - 400, "P", "/gone/d.mp3", "Soft Focus", "Rae & The Tides"),
    ];
    let text: String = plays.iter().map(|(at, side, key, t, a)| format!("{at}\t{side}\t{key}\t{t}\t{a}\n")).collect();
    std::fs::create_dir_all(data).expect("data dir");
    std::fs::write(data.join("plays.tsv"), text).expect("plays");
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "target/shots".into()));
    std::fs::create_dir_all(&out).expect("output dir");
    // Saved state goes to a fresh folder, so runs neither read nor change the DJ's own.
    let data = out.join("data");
    let _ = std::fs::remove_dir_all(&data);
    // A sound of the DJ's own for the pads.
    std::fs::create_dir_all(data.join("samples")).expect("samples dir");
    tone(&data.join("samples").join("My Horn.wav"));
    djsugar::set_data_dir(data);
    if std::env::var_os("DJSUGAR_MUSIC").is_none() {
        let music = out.join("music");
        std::fs::create_dir_all(&music).expect("music dir");
        tone(&music.join("Shots - Tone.wav"));
        let words = "[00:00.20]First the quiet comes\n[00:01.60]Then a line that comes around again\n[00:03.00]\
                     Words light up as they are sung\n[00:04.40]Then a line that comes around again\n[00:05.80]\
                     A long one that will have to wrap on to a second row of the page\n[00:07.40]And the last";
        std::fs::write(music.join("Shots - Tone.lrc"), words).expect("words");
        cover(&music.join("cover.png"));
        // With FFmpeg on hand, a music video beside the tone, for the player's video to show.
        let _ = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25:duration=10"])
            // VP9 in WebM with key frames five seconds apart, as phones are sent from YouTube.
            .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9", "-g", "125", "-deadline", "realtime", "-cpu-used", "8"])
            .arg(music.join("Shots - Tone.webm"))
            .status();
        // Run again with the folder in the library's roots.
        let me = std::env::current_exe().expect("own path");
        let status = std::process::Command::new(me)
            .args(std::env::args_os().skip(1))
            .env("DJSUGAR_MUSIC", &music)
            .status()
            .expect("run again");
        std::process::exit(status.code().unwrap_or(1));
    }
    let mut faults = Vec::new();
    let mut perf = Vec::new();
    // DJSUGAR_SHOTS names the one size to draw, for a quick look at a change.
    let only = std::env::var("DJSUGAR_SHOTS").ok();
    // DJSUGAR_SHOTS_FIT draws only the decks and the player on screens from a laptop's to 4K and a phone's.
    if std::env::var_os("DJSUGAR_SHOTS_FIT").is_some() {
        fit(&out);
        return;
    }
    // DJSUGAR_SHOTS_ABOUT draws only the About page, on a phone and a desktop.
    if std::env::var_os("DJSUGAR_SHOTS_ABOUT").is_some() {
        about(&out);
        return;
    }
    // DJSUGAR_SHOTS_EQ draws only the equalizer's sheet, opened from the player's home, on a phone and a desktop.
    if std::env::var_os("DJSUGAR_SHOTS_EQ").is_some() {
        equalizer(&out);
        return;
    }
    // DJSUGAR_SHOTS_FXPADS draws only the decks with their pads on FX, two boxes playing, on phones and a desktop.
    if std::env::var_os("DJSUGAR_SHOTS_FXPADS").is_some() {
        fx_pads(&out);
        return;
    }
    // DJSUGAR_SHOTS_SERVICES draws only the Streaming page, its service mods and a mod's key window.
    if std::env::var_os("DJSUGAR_SHOTS_SERVICES").is_some() {
        services(&out);
        return;
    }
    // DJSUGAR_SHOTS_SKINS draws only the decks and the player in each built-in skin and a loud one, and Settings.
    if std::env::var_os("DJSUGAR_SHOTS_SKINS").is_some() {
        skins(&out);
        return;
    }
    let lit = std::env::var_os("DJSUGAR_SHOTS_LIGHT").is_some();
    // Lit, each setup page and each pad bank of the show come first, then the console's pages.
    if lit {
        lighting(&out);
    }
    let sizes = if lit { &LIGHT_SIZES[..] } else { &SIZES[..] };
    for &(name, w, h, scale) in sizes {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let mut r = Renderer::offscreen(w, h).expect("offscreen renderer");
        played(&out.join("data"));
        let mut ui = Ui::new(read_dir_sample);
        // The sizes drawn as a phone's are drawn at its scale, the player as on one.
        if scale < 1.0 || w < h {
            ui.listen_boost = 2.0;
        }
        ui.resize(w, h, scale);
        ui.render(&mut r);
        let t = std::time::Instant::now();
        for _ in 0..FRAMES {
            ui.render(&mut r);
        }
        let ms = t.elapsed().as_secs_f64() * 1e3 / f64::from(FRAMES);
        perf.push(format!("| {name} | {w}x{h} | {ms:.2} |"));
        // DJSUGAR_SHOTS_SOUNDS draws only the pads' sound controls and the effect slots.
        if std::env::var_os("DJSUGAR_SHOTS_SOUNDS").is_some() {
            sound_controls(&mut ui, &mut r, &out, name, &mut faults);
            wide_bars(&mut ui, &mut r, &out, name, &mut faults);
            continue;
        }
        // DJSUGAR_SHOTS_LIGHT draws only the lighting console, at phone sizes lying down too.
        if std::env::var_os("DJSUGAR_SHOTS_LIGHT").is_some() {
            light_pages(&mut ui, &mut r, &out, name, &mut faults);
            continue;
        }
        // DJSUGAR_SHOTS_EDITOR draws only the mapping editor.
        if std::env::var_os("DJSUGAR_SHOTS_EDITOR").is_some() {
            editor(&mut ui, &mut r, &out, name, &mut faults);
            continue;
        }
        for view in VIEWS {
            // Only Listen and Games stand upright; every other mode turns the phone on its side.
            if h > w && !matches!(view, "LIB" | "GAMES") {
                continue;
            }
            let tab = format!("View({})", view_name(view));
            // Wide windows show the six modes; every view is also on Ctrl+Alt+1 to 9 and 0.
            let wide = w as f32 / scale >= 1100.0;
            if wide {
                let n = VIEWS.iter().position(|v| *v == view).unwrap_or(0);
                let digit = if n == 9 { '0' } else { char::from(b'1' + n as u8) };
                ui.key(Key::Char(digit), Mods { ctrl: true, alt: true, shift: false, meta: false });
            } else if !ui.tap(&tab) && !via_decks(&mut ui, &mut r, &tab) {
                faults.push(format!("{name}: no {view} tab"));
                continue;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            ui.render(&mut r);
            ui.render(&mut r);
            let shown = ui.targets();
            // The player keeps only the modes above it (its own search is on its library page).
            // Prepare keeps them too, as the decks' tools are not its own.
            let player = matches!(view, "LIB" | "PREP" | "LIGHT" | "CREATE" | "GAMES") && !wide;
            // Every bar names the six modes alone; Perform's panes are under them only in Perform.
            for mode in ["Dj", "Prepare", "Lib", "Light", "Create", "Games"] {
                if !shown.iter().any(|(t, _)| *t == format!("View({mode})")) {
                    faults.push(format!("{name} {view}: the bar lost the {mode} mode"));
                }
            }
            let panes = shown.iter().any(|(t, _)| t == "View(Wave)" || t == "View(Ctl)");
            if !wide && panes == player {
                faults.push(format!("{name} {view}: Perform's panes shown {panes} outside Perform's"));
            }
            for want in TOOLBAR.iter().filter(|t| !player && (!wide || !t.starts_with("Browse"))) {
                if !shown.iter().any(|(t, _)| t == want) {
                    faults.push(format!("{name} {view}: toolbar lost {want}"));
                }
            }
            for (t, [x, y, tw, th]) in shown {
                let (lw, lh) = (w as f32 / ui.scale(), h as f32 / ui.scale());
                if x < -0.5 || y < -0.5 || x + tw > lw + 0.5 || y + th > lh + 0.5 {
                    faults.push(format!("{name} {view}: {t} off screen at {x:.0},{y:.0} {tw:.0}x{th:.0}"));
                }
                if (tw < 20.0 || th < 18.0) && !t.starts_with("Library") && !t.starts_with("Wave") {
                    faults.push(format!("{name} {view}: {t} too small to touch, {tw:.0}x{th:.0} at {x:.0},{y:.0}"));
                }
            }
            save(&r, &out.join(format!("{name}-{}.png", view.to_lowercase())));
            // One frame more: Prepare's MIXES section, its controls on screen and big enough to touch.
            if view == "PREP" && ui.tap("Prepare(Section(2))") {
                ui.render(&mut r);
                ui.render(&mut r);
                let (lw, lh) = (w as f32 / ui.scale(), h as f32 / ui.scale());
                for (t, [x, y, tw, th]) in ui.targets().into_iter().filter(|(t, _)| t.starts_with("Prepare(Mix")) {
                    if x < -0.5 || y < -0.5 || x + tw > lw + 0.5 || y + th > lh + 0.5 || tw < 24.0 || th < 24.0 {
                        faults.push(format!("{name} MIXES: {t} at {x:.0},{y:.0} {tw:.0}x{th:.0}"));
                    }
                }
                save(&r, &out.join(format!("{name}-mixes.png")));
                ui.tap("Prepare(Section(0))");
            }
            if view == "LIGHT" {
                light_pages(&mut ui, &mut r, &out, name, &mut faults);
            }
            // Create's sections, each on screen and big enough to touch, once it has slid in.
            if view == "CREATE" {
                for n in 0..6 {
                    if !ui.tap(&format!("Create(Section({n}))")) {
                        continue;
                    }
                    settle(&mut ui, &mut r);
                    let (lw, lh) = (w as f32 / ui.scale(), h as f32 / ui.scale());
                    for (t, [x, y, tw, th]) in ui.targets().into_iter().filter(|(t, _)| t.starts_with("Create(")) {
                        if x < -0.5 || y < -0.5 || x + tw > lw + 0.5 || y + th > lh + 0.5 || tw < 20.0 || th < 18.0 {
                            faults.push(format!("{name} CREATE {n}: {t} at {x:.0},{y:.0} {tw:.0}x{th:.0}"));
                        }
                    }
                    save(&r, &out.join(format!("{name}-create-{n}.png")));
                }
                ui.tap("Create(Section(0))");
            }
            if view == "LIB" {
                listening(&mut ui, &mut r, &out, name, &mut faults);
            }
            // Running, Automix holds the crossfader and says so on it.
            if view == "DJ" && ui.tap("AutoDj") {
                ui.render(&mut r);
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-dj-automix.png")));
                // Flow mode: the section shows the song Flow mixes into next and the mix it planned.
                let side = ui.tap("ToggleSide");
                ui.render(&mut r);
                ui.tap("SideTab(0)");
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-dj-automix-classic.png")));
                if ui.tap("MixPick(MixFlow, 1)") {
                    ui.render(&mut r);
                    ui.render(&mut r);
                    save(&r, &out.join(format!("{name}-dj-automix-flow.png")));
                    ui.tap("MixPick(MixFlow, 0)");
                } else {
                    faults.push(format!("{name}: no Flow mode in Automix"));
                }
                if side {
                    ui.tap("ToggleSide");
                }
                ui.tap("AutoDj");
                ui.render(&mut r);
            }
            // The pad aimed at a deck, where it has the room to offer that; then back at the master.
            if view == "FX" && ui.tap("XyAim") {
                ui.render(&mut r);
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-fx-deck.png")));
                ui.tap("XyAim");
                ui.tap("XyAim");
            }
        }
        // The decks' walk is drawn lying only: upright the phone turns for them.
        if h > w {
            continue;
        }
        menu(&mut ui, &mut r, name, &mut faults);
        save(&r, &out.join(format!("{name}-menu.png")));
        settings(&mut ui, &mut r, &out, name, &mut faults);
        editor(&mut ui, &mut r, &out, name, &mut faults);
        windows(&mut ui, &mut r, &out, name, &mut faults);
        edit_sounds(&mut ui, &mut r, &out, name, &mut faults);
        if w as f32 / scale >= 1100.0 {
            wide_bars(&mut ui, &mut r, &out, name, &mut faults);
        }
        four(&mut ui, &mut r, &out, name, &mut faults);
        sound_controls(&mut ui, &mut r, &out, name, &mut faults);
        // The same moment on the old GPU, the new one, the old again: only where the old drew it the same both
        // times (nothing moving) must the new agree.
        let mut fresh = Renderer::offscreen(w, h).expect("second renderer");
        let still = (0..20).find_map(|_| {
            ui.render(&mut r);
            let old = pixels(&r);
            ui.render(&mut fresh);
            let new = pixels(&fresh);
            ui.render(&mut r);
            std::thread::sleep(std::time::Duration::from_millis(100));
            (pixels(&r) == old).then_some(old == new)
        });
        r = fresh;
        if still == Some(false) {
            faults.push(format!("{name}: frame changes when the GPU is recreated, as after leaving the app"));
        }
        typing(&mut ui, &mut r, name, &out, &mut faults);
        searching(&mut ui, &mut r, name, &out, &mut faults);
        save(&r, &out.join(format!("{name}-typed.png")));
        ui.tap("View(Lib)");
        ui.key(Key::Escape, Mods::default());
        ui.key(Key::Escape, Mods::default());
        ui.render(&mut r);
        if let Some((_, [x, y, w, _])) = ui.targets().into_iter().find(|(t, _)| t == "Library") {
            let (px, py) = ((x + w * 0.3) * ui.scale(), (y + 11.0) * ui.scale());
            ui.pointer_down(8, px, py);
            ui.pointer_up(8, py);
            ui.render(&mut r);
        }
        // File › Import and File › Export each open their dialog, which closes again.
        for (word, open) in [("import", "Interop(Open(false))"), ("export", "Interop(Open(true))")] {
            ui.tap("AppMenu");
            ui.render(&mut r);
            ui.tap("Submenu(0)");
            ui.render(&mut r);
            if !ui.tap(open) {
                faults.push(format!("{name}: File has no {word}"));
                ui.back();
                continue;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            ui.render(&mut r);
            ui.render(&mut r);
            save(&r, &out.join(format!("{name}-{word}.png")));
            if !ui.tap("Interop(Close)") {
                faults.push(format!("{name}: the {word} dialog does not close"));
            }
            ui.render(&mut r);
        }
        if ui.tap("LoadSelected(0)") {
            for _ in 0..30 {
                ui.render(&mut r);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            ui.tap("View(Dj)");
            ui.render(&mut r);
            for pad in ["Pad(0, 0)", "Pad(0, 1)"] {
                ui.tap(pad);
                ui.render(&mut r);
            }
            ui.render(&mut r);
            save(&r, &out.join(format!("{name}-loaded.png")));
            // A deck is playing, so quitting asks first; Cancel leaves the app running.
            if ui.playing() {
                ui.ask_quit();
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-quit.png")));
                if ui.quit() || !ui.tap("QuitCancel") {
                    faults.push(format!("{name}: quitting while a deck plays does not ask"));
                }
                ui.render(&mut r);
            }
            // Wide windows: the side panel's tabs, each must open.
            if ui.tap("ToggleSide") {
                ui.render(&mut r);
                for (n, tab) in ["automix", "info", "cues", "lyrics", "sidelist", "related"].iter().enumerate() {
                    if !ui.tap(&format!("SideTab({n})")) {
                        faults.push(format!("{name}: no side panel {tab} tab"));
                    }
                    ui.render(&mut r);
                    // A track's menu puts it on Automix's list, where it shows with a way off again.
                    if n == 0
                        && let Some((_, [x, y, w, _])) = ui.targets().into_iter().find(|(t, _)| t == "Library")
                    {
                        ui.context((x + w * 0.3) * ui.scale(), (y + 11.0) * ui.scale());
                        ui.render(&mut r);
                        if !ui.tap("MenuQueue") {
                            faults.push(format!("{name}: track menu has no Add to Automix"));
                        }
                        ui.render(&mut r);
                        // The same menu puts it on the Sidelist, which then has a row for it.
                        ui.context((x + w * 0.3) * ui.scale(), (y + 11.0) * ui.scale());
                        ui.render(&mut r);
                        if !ui.tap("MenuSide") {
                            faults.push(format!("{name}: track menu has no Add to Sidelist"));
                        }
                        ui.render(&mut r);
                        ui.tap("SideTab(4)");
                        ui.render(&mut r);
                        save(&r, &out.join(format!("{name}-sidelist-row.png")));
                        if !ui.targets().iter().any(|(t, _)| t == "SideLoad(0, 1)") {
                            faults.push(format!("{name}: the added track is not on the Sidelist"));
                        }
                        ui.tap("SideTab(0)");
                        ui.render(&mut r);
                        // Length and style each open their choices; Phrases is the last length.
                        ui.tap("MixMenu(MixLength)");
                        ui.render(&mut r);
                        save(&r, &out.join(format!("{name}-automix-length.png")));
                        if !ui.tap("MixPick(MixLength, 6)") {
                            faults.push(format!("{name}: Automix's lengths have no Phrases"));
                        }
                        ui.render(&mut r);
                        // The Order button opens its menu, and a pick closes it.
                        ui.tap("OrderMenu");
                        ui.render(&mut r);
                        save(&r, &out.join(format!("{name}-automix-order.png")));
                        // A list of one has nothing to order, so its menu can only be closed.
                        if !ui.tap("MixOrder(6)") && !ui.tap("MenuClose") {
                            faults.push(format!("{name}: no Automix order menu"));
                        }
                        ui.render(&mut r);
                        // A row dragged over another shows where it would land, and lands there.
                        let row = |ui: &Ui, n: usize| {
                            let name = format!("QueueRow({n})");
                            ui.targets()
                                .into_iter()
                                .find(|(t, _)| *t == name)
                                .map(|(_, [x, y, w, h])| (x + w * 0.4, y + h * 0.5))
                        };
                        if let (Some(from), Some(to)) = (row(&ui, 0), row(&ui, 1)) {
                            ui.pointer_down(0, from.0, from.1);
                            ui.pointer_move(0, to.0, to.1 + 4.0);
                            ui.render(&mut r);
                            save(&r, &out.join(format!("{name}-automix-drag.png")));
                            ui.pointer_up(0, to.1 + 4.0);
                            ui.render(&mut r);
                        }
                        // Running, Automix marks what it holds: the crossfader and the mix to come.
                        ui.tap("AutoDj");
                        ui.render(&mut r);
                        save(&r, &out.join(format!("{name}-automix-on.png")));
                        ui.tap("AutoDj");
                        ui.render(&mut r);
                        if !ui.targets().iter().any(|(t, _)| t == "QueueRemove(0)") {
                            faults.push(format!("{name}: the added track is not on the Automix list"));
                        }
                    }
                    save(&r, &out.join(format!("{name}-side-{tab}.png")));
                }
                ui.tap("ToggleSide");
                ui.render(&mut r);
            }
            // A new playlist starts named by typing: the name must stick.
            if ui.tap("NewPlaylist") {
                ui.render(&mut r);
                if ui.targets().iter().any(|(t, _)| t == "NameField") {
                    for _ in 0..12 {
                        ui.key(Key::Backspace, Mods::default());
                    }
                    ui.text("Warm Up");
                    ui.render(&mut r);
                    save(&r, &out.join(format!("{name}-naming.png")));
                    ui.key(Key::Enter, Mods::default());
                    ui.render(&mut r);
                    if ui.typing() || ui.targets().iter().any(|(t, _)| t == "NameField") {
                        faults.push(format!("{name}: Enter did not end naming"));
                    }
                } else {
                    faults.push(format!("{name}: new playlist has no name field"));
                }
            }
            // A long press on a sample pad lists the samples, the DJ's own sound last; a pick lands on the pad.
            if ui.tap("Mode(0, Samples)")
                && let Some((_, [x, y, w, h])) = ui.targets().into_iter().find(|(t, _)| t == "Pad(0, 0)")
            {
                ui.context((x + w * 0.5) * ui.scale(), (y + h * 0.5) * ui.scale());
                ui.render(&mut r);
                if ui.targets().iter().any(|(t, _)| t == "Picker") {
                    ui.wheel(100.0, 100.0, -1e5);
                    ui.render(&mut r);
                    save(&r, &out.join(format!("{name}-picker.png")));
                    if ui.tap("PickerTab(1)") {
                        ui.render(&mut r);
                        save(&r, &out.join(format!("{name}-picker-drums.png")));
                        // The DJ's own sounds, on their own tab, for the trim below.
                        ui.tap("PickerTab(6)");
                    } else {
                        faults.push(format!("{name}: the sample list has no tabs"));
                    }
                    // With no microphone a take says so and nothing is left running.
                    if !ui.tap("SoundRec") {
                        faults.push(format!("{name}: the sample list has no record button"));
                    }
                    ui.render(&mut r);
                    // The DJ's own sound is the last one: coming from the end of the list, the first cell that is one.
                    if let Some((_, [x, y, w, h])) = ui.targets().into_iter().rfind(|(t, _)| t == "Picker") {
                        let cells = (0..(h / 30.0) as usize)
                            .flat_map(|row| (0..(w / 40.0) as usize).map(move |col| (row as f32, col as f32)));
                        for (row, col) in cells {
                            let at = (y + h - 17.0 - row * 30.0) * ui.scale();
                            ui.pointer_down(9, (x + w - 20.0 - col * 40.0) * ui.scale(), at);
                            ui.pointer_up(9, at);
                            ui.render(&mut r);
                            if ui.targets().iter().any(|(t, _)| t == "CutOpen") {
                                break;
                            }
                        }
                    }
                    if ui.tap("CutOpen") {
                        ui.render(&mut r);
                        if let Some((_, [x, y, w, h])) = ui.targets().into_iter().find(|(t, _)| t == "Cut") {
                            for at in [0.2, 0.7] {
                                ui.pointer_down(9, (x + w * at) * ui.scale(), (y + h * 0.5) * ui.scale());
                                ui.pointer_up(9, (y + h * 0.5) * ui.scale());
                            }
                            ui.render(&mut r);
                            save(&r, &out.join(format!("{name}-cut.png")));
                            ui.tap("CutPlay");
                            ui.tap("CutClose");
                            ui.render(&mut r);
                            if ui.targets().iter().any(|(t, _)| t == "Cut") {
                                faults.push(format!("{name}: cancel left the sound open for cutting"));
                            }
                        } else {
                            faults.push(format!("{name}: trim shows no sound to cut"));
                        }
                    } else {
                        faults.push(format!("{name}: the DJ's own sound cannot be trimmed"));
                    }
                    ui.tap("PickerClose");
                    ui.render(&mut r);
                } else {
                    faults.push(format!("{name}: a held sample pad lists nothing"));
                }
            }
            // The mini player takes the whole window, and its FULL button gives it back.
            ui.tap("AppMenu");
            ui.render(&mut r);
            ui.tap("Submenu(1)");
            ui.render(&mut r);
            if ui.tap("Mini") {
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-mini.png")));
                if !ui.tap("Mini") {
                    faults.push(format!("{name}: the mini player has no way back"));
                }
            } else {
                faults.push(format!("{name}: View has no Mini Player"));
                ui.back();
            }
            ui.render(&mut r);
            // The first-mix tour starts from the Help menu, shows its card and ends from it.
            ui.tap("AppMenu");
            ui.render(&mut r);
            ui.tap("Submenu(2)");
            ui.render(&mut r);
            if ui.tap("Tour") {
                ui.render(&mut r);
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-tour.png")));
                if !ui.tap("TourSkip") || !ui.tap("Tour") {
                    faults.push(format!("{name}: the tour's card has no buttons"));
                }
            } else {
                faults.push(format!("{name}: Help has no tour"));
                ui.back();
            }
            ui.render(&mut r);
            if ui.targets().iter().any(|(t, _)| t == "TourCard") {
                faults.push(format!("{name}: the tour did not end"));
            }
            // The effects bar: a slot's list opens, a pick loads it and turns it on.
            if !ui.targets().iter().any(|(t, _)| t == "FxName(0, 0)") {
                ui.key(Key::Char('e'), Mods { ctrl: true, ..Mods::default() });
                ui.render(&mut r);
            }
            if ui.tap("FxName(0, 0)") {
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-fx.png")));
                // The effects are grouped: the last group holds the equalizers.
                if ui.tap("Submenu(5)") {
                    ui.render(&mut r);
                    save(&r, &out.join(format!("{name}-fx-group.png")));
                }
                if !ui.tap("FxPick(0, 0, 29)") {
                    faults.push(format!("{name}: no effect list"));
                }
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-fx-on.png")));
                // Its own parameters open from the same list, one slider each.
                if ui.tap("FxName(0, 0)") {
                    ui.render(&mut r);
                    if ui.tap("FxEdit(0, 0)") {
                        ui.render(&mut r);
                        let sliders = ui.targets().iter().filter(|(t, _)| t.starts_with("FxParam(")).count();
                        if sliders != 8 {
                            faults.push(format!("{name}: the graphic equalizer shows {sliders} sliders, not 8"));
                        }
                        save(&r, &out.join(format!("{name}-fx-edit.png")));
                    } else {
                        faults.push(format!("{name}: no way to an effect's parameters"));
                    }
                    ui.key(Key::Escape, Mods::default());
                    ui.render(&mut r);
                }
            } else {
                faults.push(format!("{name}: no effects bar"));
            }
            // The list's Filter button shows the chips.
            ui.tap("ToggleFilters");
            ui.render(&mut r);
            // Right-click the Near BPM chip: its editor must open and a choice must close it.
            if let Some((_, [x, y, w, h])) = ui.targets().into_iter().find(|(t, _)| t == "Filter(0)") {
                ui.context((x + w * 0.5) * ui.scale(), (y + h * 0.5) * ui.scale());
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-chip.png")));
                if !ui.tap("ChipSet(0, 2)") {
                    faults.push(format!("{name}: no Near BPM chip editor"));
                }
                ui.tap("Filter(0)");
                ui.render(&mut r);
            }
            // Right-click a heading, hide BPM: its heading must go, and Reset must bring it back.
            if let Some((_, [x, y, w, h])) = ui.targets().into_iter().find(|(t, _)| t == "Sort(Title)") {
                // Columns persist, so compare with what was shown before rather than assume.
                let before = ui.targets().iter().any(|(t, _)| t == "Sort(Bpm)");
                ui.context((x + w * 0.5) * ui.scale(), (y + h * 0.5) * ui.scale());
                ui.render(&mut r);
                save(&r, &out.join(format!("{name}-columns.png")));
                if !ui.tap("ToggleColumn(Bpm)") {
                    faults.push(format!("{name}: no column chooser"));
                }
                ui.render(&mut r);
                if ui.targets().iter().any(|(t, _)| t == "Sort(Bpm)") == before {
                    faults.push(format!("{name}: toggling the BPM column changed nothing"));
                }
                ui.key(Key::Escape, Mods::default());
                ui.render(&mut r);
                if let Some((_, [x, y, w, h])) = ui.targets().into_iter().find(|(t, _)| t == "Sort(Title)") {
                    ui.context((x + w * 0.5) * ui.scale(), (y + h * 0.5) * ui.scale());
                    ui.render(&mut r);
                    if !ui.tap("ResetColumns") {
                        ui.tap("ToggleColumn(Bpm)");
                    }
                    ui.key(Key::Escape, Mods::default());
                    ui.render(&mut r);
                }
            }
        }
    }
    let table = format!("| size | pixels | ms per frame, software GPU |\n|---|---|---|\n{}\n", perf.join("\n"));
    print!("{table}");
    std::fs::write(out.join("perf.md"), table).expect("perf table");
    faults.sort();
    faults.dedup();
    for f in &faults {
        println!("::error::{f}");
    }
    println!("{} frames, {} faults", SIZES.len() * (VIEWS.len() + 1), faults.len());
    if !faults.is_empty() {
        std::process::exit(1);
    }
}

fn view_name(v: &str) -> &str {
    match v {
        "DJ" => "Dj",
        "WAVE" => "Wave",
        "LIB" => "Lib",
        "FX" => "Fx",
        "STREAM" => "Stream",
        "PREP" => "Prepare",
        "LIGHT" => "Light",
        "CREATE" => "Create",
        "GAMES" => "Games",
        _ => "Ctl",
    }
}

/// Tap the hub field, type, lose focus, come back and type more: the text must survive.
fn typing(ui: &mut Ui, r: &mut Renderer<'_>, name: &str, out: &Path, faults: &mut Vec<String>) {
    if !ui.tap("View(Stream)") {
        ui.key(Key::Char('5'), Mods { ctrl: true, alt: true, shift: false, meta: false });
    }
    ui.render(r);
    // Spotify asks for a sign-in before it lists anything; the query is still empty, so no service is asked.
    if ui.tap("HubService(Spotify)") || ui.tap("StreamFrom(Spotify)") {
        ui.render(r);
        if !ui.targets().iter().any(|t| t.0 == "HubSignIn") {
            faults.push(format!("{name}: Spotify has no sign-in button"));
        }
        save(r, &out.join(format!("{name}-spotify.png")));
        if !(ui.tap("HubService(YouTube)") || ui.tap("StreamFrom(YouTube)")) {
            faults.push(format!("{name}: no way back to YouTube"));
        }
        ui.render(r);
    } else {
        faults.push(format!("{name}: no Spotify among the services"));
    }
    // Mixcloud is searched with no account; its tab must still show the search.
    if ui.tap("HubService(Mixcloud)") || ui.tap("StreamFrom(Mixcloud)") {
        ui.render(r);
        if !ui.targets().iter().any(|t| t.0 == "HubFocus") {
            faults.push(format!("{name}: Mixcloud has no search field"));
        }
        save(r, &out.join(format!("{name}-mixcloud.png")));
        if !(ui.tap("HubService(YouTube)") || ui.tap("StreamFrom(YouTube)")) {
            faults.push(format!("{name}: no way back to YouTube from Mixcloud"));
        }
        ui.render(r);
    }
    if !ui.tap("HubFocus") {
        faults.push(format!("{name}: no hub search field"));
        return;
    }
    if !ui.typing() {
        faults.push(format!("{name}: tapping the search field does not start typing"));
    }
    ui.text("gone");
    ui.render(r);
    if !ui.tap("HubClear") || !ui.query().is_empty() || !ui.typing() {
        faults.push(format!("{name}: the X does not empty the search field and leave it ready"));
    }
    // The space bar reaches a field as a key, not as text.
    ui.text("daft");
    ui.key(Key::Space, Mods::default());
    ui.release_all();
    ui.render(r);
    ui.tap("HubFocus");
    ui.text("punkx");
    ui.key(Key::Backspace, Mods::default());
    ui.render(r);
    if !ui.typing() {
        faults.push(format!("{name}: focus lost after a release"));
    }
    ui.tap("View(Dj)");
    ui.render(r);
    if ui.typing() {
        faults.push(format!("{name}: still typing after leaving the field"));
    }
    ui.tap("View(Stream)");
    ui.render(r);
    if ui.query() != "daft punk" {
        faults.push(format!("{name}: typed \"{}\", wanted \"daft punk\"", ui.query()));
    }
}

/// The top bar's search on the decks: its box at the size it opens at, growing, grown, dragged and reset, and
/// retracted by a touch outside and brought back by the field.
fn searching(ui: &mut Ui, r: &mut Renderer<'_>, name: &str, out: &Path, faults: &mut Vec<String>) {
    let settle = |ui: &mut Ui, r: &mut Renderer<'_>| {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            ui.render(r);
        }
    };
    let has = |ui: &Ui, t: &str| ui.targets().iter().any(|h| h.0 == t);
    if !ui.tap("View(Dj)") {
        ui.key(Key::Char('1'), Mods { ctrl: true, alt: true, shift: false, meta: false });
    }
    ui.render(r);
    if !ui.tap("SearchFocus") {
        faults.push(format!("{name}: no search field on the decks"));
        return;
    }
    ui.text("tone");
    settle(ui, r);
    if !has(ui, "FindList") {
        faults.push(format!("{name}: typing in the top bar opens no search box"));
        return;
    }
    save(r, &out.join(format!("{name}-search.png")));
    ui.tap("FindGrow");
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        ui.render(r);
    }
    save(r, &out.join(format!("{name}-search-growing.png")));
    settle(ui, r);
    save(r, &out.join(format!("{name}-search-tall.png")));
    if !has(ui, "FindReset") {
        faults.push(format!("{name}: the grown search box has no way back to its size"));
    }
    ui.tap("FindReset");
    ui.render(r);
    ui.drag("FindEdge", 0.0, 90.0);
    settle(ui, r);
    save(r, &out.join(format!("{name}-search-dragged.png")));
    ui.tap("FindReset");
    settle(ui, r);
    if has(ui, "FindReset") {
        faults.push(format!("{name}: the search box at its first size still offers to reset it"));
    }
    ui.tap("Play(0)");
    settle(ui, r);
    if has(ui, "FindList") {
        faults.push(format!("{name}: a touch outside the search box leaves it open"));
    }
    ui.tap("SearchFocus");
    settle(ui, r);
    if !has(ui, "FindList") {
        faults.push(format!("{name}: the search field does not bring its box back"));
    }
    ui.tap("SearchClear");
    ui.key(Key::Escape, Mods::default());
    settle(ui, r);
}

/// The player's other faces: its library page, the song playing as a page of its own, and what plays next.
fn listening(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    let settle = |ui: &mut Ui, r: &mut Renderer<'_>| {
        for _ in 0..24 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            ui.render(r);
        }
    };
    if !ui.tap("ListenTab(1)") {
        faults.push(format!("{name}: the player has no library page"));
        return;
    }
    settle(ui, r);
    save(r, &out.join(format!("{name}-lib-songs.png")));
    if !ui.tap("ListenAll") {
        faults.push(format!("{name}: the player's library has nothing to play"));
    }
    settle(ui, r);
    // Upright the song playing is a strip that opens; on its side it is there already.
    let sheet = ui.tap("ListenOpen");
    settle(ui, r);
    save(r, &out.join(format!("{name}-lib-now.png")));
    // The words in place of the cover, then over the music's pictures, then the pictures alone.
    for (tap, shot) in [("ListenWords", "words"), ("ListenVis", "words-vis"), ("ListenWords", "vis"), ("ListenVis", "")]
    {
        ui.tap(tap);
        if !shot.is_empty() {
            settle(ui, r);
            save(r, &out.join(format!("{name}-lib-{shot}.png")));
        }
    }
    // The music video in the visualizer's place, picked from what rises out of its button when held.
    if music_video() && ui.hold("ListenVis") {
        settle(ui, r);
        save(r, &out.join(format!("{name}-lib-ways.png")));
        if ui.tap("ListenVisMode(2)") {
            // The video's first frame comes when its decoder has it: waited for, within bounds, on a busy machine.
            for n in 0..40 {
                if n >= 3 && ui.targets().iter().any(|t| t.0 == "ListenFilm") {
                    break;
                }
                settle(ui, r);
            }
            save(r, &out.join(format!("{name}-lib-video.png")));
            ui.tap("ListenWords");
            settle(ui, r);
            save(r, &out.join(format!("{name}-lib-video-words.png")));
            // Its mark is there while it has a picture: gone for a moment as the short clip starts over.
            for _ in 0..10 {
                if ui.targets().iter().any(|t| t.0 == "ListenFilm") {
                    break;
                }
                settle(ui, r);
            }
            // Over the whole window with the words, then with them folded away, then back on the page.
            if ui.tap("ListenFilm") {
                settle(ui, r);
                settle(ui, r);
                save(r, &out.join(format!("{name}-lib-film-words.png")));
                // The search over full screen, typed into, then closed by its keys with the words still there.
                if woken(ui, r, "ListenFind") {
                    ui.text("daft punk");
                    settle(ui, r);
                    save(r, &out.join(format!("{name}-lib-film-find.png")));
                    ui.key(Key::Char('s'), Mods { ctrl: true, ..Mods::default() });
                    settle(ui, r);
                    save(r, &out.join(format!("{name}-lib-film-found.png")));
                } else {
                    faults.push(format!("{name}: full screen has no search"));
                }
                woken(ui, r, "ListenWords");
                settle(ui, r);
                save(r, &out.join(format!("{name}-lib-film.png")));
                if !woken(ui, r, "ListenFilm") {
                    faults.push(format!("{name}: full screen has no way back"));
                }
            } else {
                faults.push(format!("{name}: the music video has no mark for full screen"));
                ui.tap("ListenWords");
            }
            settle(ui, r);
        } else {
            faults.push(format!("{name}: the visualizer's ways have no music video"));
        }
        ui.tap("ListenVis");
        settle(ui, r);
    }
    if ui.tap("ListenQueue") {
        settle(ui, r);
        save(r, &out.join(format!("{name}-lib-next.png")));
        ui.tap("ListenQueue");
    } else {
        faults.push(format!("{name}: the song playing does not show what plays next"));
    }
    if sheet && !ui.tap("ListenClose") {
        faults.push(format!("{name}: the song playing cannot be sent back down"));
    }
    // What plays next lies over the way down, so that may take a second tap.
    for _ in 0..3 {
        settle(ui, r);
        if !ui.tap("ListenClose") {
            break;
        }
    }
    ui.tap("ListenToggle");
    // The search: bare, then with a word the library has songs for.
    ui.tap("ListenTab(2)");
    settle(ui, r);
    if ui.tap("ListenField") {
        settle(ui, r);
        save(r, &out.join(format!("{name}-lib-search.png")));
        ui.text("daft punk");
        settle(ui, r);
        save(r, &out.join(format!("{name}-lib-found.png")));
        // The artist the search found first, when the catalogue could be reached; then one of their records.
        if ui.tap("ListenWho(1, 0)") {
            settle(ui, r);
            save(r, &out.join(format!("{name}-lib-artist.png")));
            // Down to what they put out.
            let (w, h) = SIZES.iter().find(|z| z.0 == name).map_or((1080, 2400), |z| (z.1, z.2));
            ui.wheel(w as f32 * 0.5, h as f32 * 0.5, -(h as f32 * 0.3));
            settle(ui, r);
            save(r, &out.join(format!("{name}-lib-records.png")));
            if ui.tap("ListenAlbum(0)") {
                settle(ui, r);
                save(r, &out.join(format!("{name}-lib-album.png")));
                ui.tap("ListenBack");
            }
            ui.tap("ListenBack");
            settle(ui, r);
        }
        ui.tap("ListenWipe");
    } else {
        faults.push(format!("{name}: the player has no search"));
    }
    ui.tap("ListenTab(0)");
    settle(ui, r);
    save(r, &out.join(format!("{name}-lib-home.png")));
    history(ui, r, out, name, faults);
}

/// The player's History page: by day and sitting, found by a word, the decks' alone, pulled to look again, a
/// song's menu, and cleared.
/// Taps `name` on the full-screen video, first waking its controls if they have faded away.
fn woken(ui: &mut Ui, r: &mut Renderer<'_>, name: &str) -> bool {
    if !ui.targets().iter().any(|t| t.0 == name) && ui.tap("ListenFilmWake") {
        for _ in 0..24 {
            ui.render(r);
        }
    }
    ui.tap(name)
}

fn history(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    let settle = |ui: &mut Ui, r: &mut Renderer<'_>| {
        for _ in 0..24 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            ui.render(r);
        }
    };
    ui.tap("ListenTab(3)");
    settle(ui, r);
    if !ui.tap("ListenHistory") {
        faults.push(format!("{name}: the player's lists have no History"));
        return;
    }
    settle(ui, r);
    save(r, &out.join(format!("{name}-lib-history.png")));
    let song = ui.targets().into_iter().map(|t| t.0).find(|t| t.starts_with("ListenSong("));
    if song.is_none() {
        faults.push(format!("{name}: History has no song to play"));
    }
    ui.tap("SearchFocus");
    ui.text("tone");
    settle(ui, r);
    save(r, &out.join(format!("{name}-lib-history-found.png")));
    ui.tap("SearchClear");
    ui.key(Key::Escape, Mods::default());
    ui.tap("HistorySide(2)");
    settle(ui, r);
    save(r, &out.join(format!("{name}-lib-history-decks.png")));
    ui.tap("HistorySide(0)");
    settle(ui, r);
    // Pulled down from the top it offers to look again, and does once let go.
    if let Some((_, [x, y, w, _])) = ui.targets().into_iter().find(|(t, _)| t == "ListenScroll(6)") {
        let (x, y) = (x + w * 0.5, y + 20.0);
        // The first touch only ends the typing.
        ui.pointer_down(0, x, y);
        ui.pointer_up(0, y);
        ui.render(r);
        ui.pointer_down(0, x, y);
        for k in 1..=8 {
            ui.pointer_move(0, x, y + k as f32 * 30.0);
        }
        ui.render(r);
        save(r, &out.join(format!("{name}-lib-history-pull.png")));
        ui.pointer_up(0, y + 240.0);
        ui.render(r);
        ui.render(r);
        save(r, &out.join(format!("{name}-lib-history-refreshed.png")));
    }
    settle(ui, r);
    if let Some(song) = song {
        ui.hold(&song);
        settle(ui, r);
        save(r, &out.join(format!("{name}-lib-history-menu.png")));
        ui.key(Key::Escape, Mods::default());
        settle(ui, r);
    }
    // Clear asks once more before it forgets; a touch first may only close the menu.
    for _ in 0..3 {
        if !ui.targets().iter().any(|(t, _)| t.starts_with("ListenSong(")) {
            break;
        }
        ui.tap("HistoryClear");
        settle(ui, r);
        if ui.targets().iter().any(|(t, _)| t.starts_with("ListenSong(")) {
            save(r, &out.join(format!("{name}-lib-history-clear-ask.png")));
        }
    }
    save(r, &out.join(format!("{name}-lib-history-cleared.png")));
    if ui.targets().iter().any(|(t, _)| t.starts_with("ListenSong(")) {
        faults.push(format!("{name}: History still shows songs once cleared"));
    }
    ui.tap("ListenListBack");
    ui.tap("ListenTab(0)");
    settle(ui, r);
}

/// Holds a library track for its menu and opens the playlist submenu.
fn menu(ui: &mut Ui, r: &mut Renderer<'_>, name: &str, faults: &mut Vec<String>) {
    // Prepare holds the DJ's library; Listen is the player.
    if !ui.tap("View(Ctl)") {
        ui.key(Key::Char('6'), Mods { ctrl: true, alt: true, shift: false, meta: false });
    }
    // The typed shot left a search; clear it so every track shows.
    ui.key(Key::Escape, Mods::default());
    ui.key(Key::Escape, Mods::default());
    // The scan finds tracks off the main thread; give it time.
    for _ in 0..30 {
        ui.render(r);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let Some((_, [x, y, w, _])) = ui.targets().into_iter().find(|(t, _)| t == "Library") else {
        faults.push(format!("{name}: no library to hold"));
        return;
    };
    // The first track's row.
    let (px, py) = ((x + w * 0.3) * ui.scale(), (y + 11.0) * ui.scale());
    ui.pointer_down(7, px, py);
    std::thread::sleep(std::time::Duration::from_millis(700));
    ui.render(r);
    ui.pointer_up(7, py);
    ui.render(r);
    if !ui.tap("Submenu(1)") {
        faults.push(format!("{name}: no track menu"));
        return;
    }
    ui.render(r);
    ui.render(r);
    if !ui.targets().iter().any(|(t, _)| t == "Sort(Bpm)") {
        faults.push(format!("{name}: no Sort by submenu"));
    }
    // Tags: a new one from the track menu is named by typing, then listed in the sidebar.
    if ui.tap("Submenu(4)") {
        ui.render(r);
        if ui.tap("NewTag") {
            ui.render(r);
            for _ in 0..8 {
                ui.key(Key::Backspace, Mods::default());
            }
            ui.text("Peak");
            ui.render(r);
            ui.key(Key::Enter, Mods::default());
            ui.render(r);
            if ui.typing() {
                faults.push(format!("{name}: Enter did not end tag naming"));
            }
        } else {
            faults.push(format!("{name}: no New tag"));
        }
    } else {
        faults.push(format!("{name}: no Tags submenu"));
    }
}

/// Four decks switched on, deck C brought forward, then two decks again.
fn four(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    for on in [true, false] {
        for tap in ["AppMenu", "Prefs(0)", "Prefs(1)", "Pref(FourDecks)", "PrefsClose"] {
            // On a narrow screen the page is longer than the card: scrolled to until the setting shows.
            for _ in 0..40 {
                if !tap.starts_with("Pref(") || ui.targets().iter().any(|t| t.0 == tap) {
                    break;
                }
                ui.wheel(100.0, 100.0, -60.0);
                ui.render(r);
            }
            if !ui.tap(tap) {
                while ui.back() {}
                faults.push(format!("{name}: four decks: no {tap}"));
                return;
            }
            ui.render(r);
        }
        while ui.back() {}
        ui.render(r);
        ui.render(r);
        if !on {
            if ui.fore() != [0, 1] {
                faults.push(format!("{name}: decks C and D stay forward with four decks off"));
            }
            return;
        }
        // The deck behind each side brought forward, one side then the other.
        for (view, side, fore) in [("View(Dj)", 1, [0, 3]), ("View(Dj)", 0, [2, 3])] {
            ui.tap(view);
            ui.render(r);
            // Where all four are on the screen none is behind another.
            if ui.targets().iter().any(|t| t.0 == "Volume(2)") && ui.targets().iter().any(|t| t.0 == "Volume(3)") {
                continue;
            }
            if !ui.tap(&format!("Layer({side})")) {
                faults.push(format!("{name}: four decks: nothing brings the deck behind forward {view}"));
                continue;
            }
            ui.render(r);
            ui.render(r);
            if ui.fore() != fore {
                faults.push(format!("{name}: decks {:?} are forward, not {fore:?}", ui.fore()));
            }
        }
        save(r, &out.join(format!("{name}-four.png")));
        ui.tap("View(Lib)");
        ui.render(r);
    }
}

/// The pad studio's sound list: a built-in sample is edited (its gain stepped up) and saved as a copy of the DJ's
/// own, which opens again with a reset that brings the built-in back.
fn edit_sounds(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    ui.tap("View(Dj)");
    ui.render(r);
    if !ui.hold("ToggleSamplers") {
        return;
    }
    ui.render(r);
    if !ui.tap("StudioPick") {
        faults.push(format!("{name}: the pad studio has no sound list"));
        return;
    }
    ui.render(r);
    if ui.tap("CutOpen") {
        ui.tap("CutGain(true)");
        ui.tap("CutGain(true)");
        ui.render(r);
        save(r, &out.join(format!("{name}-edit.png")));
        ui.tap("CutSave");
        ui.render(r);
        save(r, &out.join(format!("{name}-edit-saved.png")));
        if ui.tap("CutOpen") {
            ui.render(r);
            save(r, &out.join(format!("{name}-edit-copy.png")));
            if !ui.tap("CutReset") {
                faults.push(format!("{name}: an edited built-in sample has no reset"));
            }
            ui.render(r);
            if ui.targets().iter().any(|(t, _)| t == "Cut") {
                faults.push(format!("{name}: a reset left the editor open"));
            }
            save(r, &out.join(format!("{name}-edit-reset.png")));
        } else {
            faults.push(format!("{name}: a saved edit cannot be opened again"));
        }
    } else {
        faults.push(format!("{name}: a built-in sample cannot be edited"));
    }
    ui.tap("PickerClose");
    ui.render(r);
    ui.tap("WinClose(Pads)");
    ui.render(r);
}

/// The app menu with its View submenu, then the Decks settings page with a menu open.
/// The small windows: holding FX opens the XY pad, holding the samplers the pad studio, holding the mic its own; each
/// stays inside the screen, smaller than it, moves by its bar and closes with its cross.
fn windows(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    ui.tap("View(Dj)");
    ui.render(r);
    let (sw, sh) = ui.targets().iter().fold((0f32, 0f32), |(w, h), (_, b)| (w.max(b[0] + b[2]), h.max(b[1] + b[3])));
    for (button, win) in [("ToggleFx", "Xy"), ("ToggleSamplers", "Pads"), ("Mic", "Mic")] {
        if !ui.hold(button) {
            faults.push(format!("{name}: no {button} to hold"));
            continue;
        }
        ui.render(r);
        let card = format!("Win({win})");
        let Some((_, b)) = ui.targets().into_iter().rev().find(|(t, _)| *t == card) else {
            faults.push(format!("{name}: holding {button} opened no {win} window"));
            continue;
        };
        if b[0] < 0.0 || b[1] < 0.0 || b[0] + b[2] > sw + 1.0 || b[1] + b[3] > sh + 1.0 {
            faults.push(format!("{name}: {win} window off screen at {:.0},{:.0} {:.0}x{:.0}", b[0], b[1], b[2], b[3]));
        }
        if b[2] * b[3] > 0.9 * sw * sh {
            faults.push(format!("{name}: {win} window fills the screen"));
        }
        save(r, &out.join(format!("{name}-win-{}.png", win.to_lowercase())));
        let mv = format!("WinMove({win})");
        ui.drag(&mv, -40.0, 30.0);
        ui.render(r);
        let Some((_, c)) = ui.targets().into_iter().rev().find(|(t, _)| *t == card) else { continue };
        if (c[0], c[1]) == (b[0], b[1]) && b[0] > 50.0 && b[1] + b[3] + 40.0 < sh {
            faults.push(format!("{name}: {win} window does not move by its bar"));
        }
        if win != "Pads" {
            ui.tap(&format!("WinClose({win})"));
            ui.render(r);
            if ui.targets().iter().any(|(t, _)| *t == card) {
                faults.push(format!("{name}: {win} window does not close"));
            }
        }
    }
    // The studio's steps, then everything shut.
    if ui.tap("StudioTab") {
        ui.tap("StudioStep(0)");
        ui.tap("StudioStep(4)");
        ui.render(r);
        save(r, &out.join(format!("{name}-win-steps.png")));
        ui.tap("StudioStep(0)");
        ui.tap("StudioStep(4)");
        ui.tap("StudioTab");
    }
    ui.tap("WinClose(Pads)");
    ui.render(r);
}

fn settings(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    ui.key(Key::Escape, Mods::default());
    ui.render(r);
    let steps: [(&str, &str); 26] = [
        ("AppMenu", ""),
        ("Submenu(1)", "appmenu"),
        ("Prefs(0)", "settings-audio"),
        ("RouteRole(0)", "settings-output-mix"),
        ("PrefsClose", ""),
        ("RouteDevice(0)", "settings-output-device"),
        ("PrefsClose", ""),
        // Three outputs: the main, headphones, and a second main.
        ("RouteAdd", ""),
        ("RouteAdd", "settings-outputs"),
        ("RouteChannels(1)", "settings-output-channels"),
        ("MenuPick(1)", ""),
        ("RouteRole(2)", "settings-output-mix-shared"),
        ("PrefsClose", ""),
        ("RouteDrop(2)", ""),
        ("RouteDrop(1)", ""),
        ("MicPick", "settings-mic"),
        ("PrefsClose", ""),
        ("Prefs(1)", ""),
        ("Pref(RateRange)", "settings"),
        ("PrefsClose", ""),
        ("Prefs(2)", "settings-mixer"),
        ("Prefs(3)", "settings-keyboard"),
        ("Bind('d')", "settings-keys"),
        ("Bind('d')", ""),
        ("Prefs(4)", "settings-controllers"),
        ("Prefs(8)", "settings-pads"),
    ];
    for (tap, shot) in steps {
        if tap == "MicPick" {
            // The microphone lies at the foot of the Sound page, under notes that run on over several lines.
            ui.drag("PrefsScroll", 0.0, -2000.0);
            ui.render(r);
        }
        // The outputs below the main and headphones sections are scrolled to until they show.
        for _ in 0..40 {
            if !tap.starts_with("Route") || ui.targets().iter().any(|t| t.0 == tap) {
                break;
            }
            ui.wheel(100.0, 100.0, -60.0);
            ui.render(r);
        }
        if !ui.tap(tap) {
            faults.push(format!("{name}: no {tap}"));
            // Shut below, so the card left open does not cover what the next walk presses.
            break;
        }
        if tap.starts_with("Bind") {
            // Play (action 'd') ships on Z since the keys were laid out where DJs' fingers know them.
            let moved = shot.is_empty();
            let k = Key::Char(if moved { 'z' } else { 'p' });
            ui.key(k, Mods::default());
            ui.key_up(k);
            // P and Z are each another action's: the page asks, and a swap moves both.
            ui.render(r);
            if !ui.tap("BindSwap") {
                faults.push(format!("{name}: no question when the key was taken"));
            }
            if ui.moved_keys() == moved {
                faults.push(format!("{name}: the key for play did not move {}", if moved { "back" } else { "to P" }));
            }
        }
        ui.render(r);
        ui.render(r);
        if !shot.is_empty() {
            save(r, &out.join(format!("{name}-{shot}.png")));
        }
    }
    ui.tap("PrefsClose");
    ui.tap("PrefsClose");
    ui.render(r);
}

/// The mapping editor: a shipped mapping drawn as its controller, a control picked, what it does, a menu; then a
/// controller with a vinyl wheel learned from nothing.
fn editor(ui: &mut Ui, r: &mut Renderer<'_>, out: &Path, name: &str, faults: &mut Vec<String>) {
    use djsugar_controllers::format::DjSugarMapping;
    let res = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../res/controllers");
    let k2 = match DjSugarMapping::read(&res.join("k2-2decks.djsugar-mapping")) {
        Ok(m) => m,
        Err(why) => return faults.push(format!("{name}: no K2 mapping: {why}")),
    };
    ui.edit_mapping("XONE:K2", k2);
    ui.render(r);
    ui.render(r);
    save(r, &out.join(format!("{name}-editor.png")));
    ui.editor_hears(&[0x9E, 0x24, 0x7F]);
    let picked = ui.targets().iter().filter(|(t, _)| t.starts_with("Ed(Control(")).count();
    if picked < 20 {
        faults.push(format!("{name}: the editor drew {picked} controls of the K2"));
    }
    for (tap, shot) in
        [("Ed(Control(3))", "editor-picked"), ("Ed(Does(0))", "editor-does"), ("Ed(Pick(1))", "editor-funcs")]
    {
        if !ui.tap(tap) {
            faults.push(format!("{name}: editor has no {tap}"));
            break;
        }
        ui.render(r);
        ui.render(r);
        save(r, &out.join(format!("{name}-{shot}.png")));
    }
    ui.key(Key::Escape, Mods::default());
    // Stock controllers drawn as themselves, moving as the hardware is played.
    let live: [(&str, &[[u8; 3]]); 4] = [
        (
            "ctl400.midi.xml",
            &[[0xB0, 0x13, 0x60], [0xB0, 0x07, 0x7F], [0x90, 0x0B, 0x7F], [0xB0, 0x21, 0x05], [0xB6, 0x1F, 0x20]],
        ),
        ("mt3.midi.xml", &[[0xB1, 0x05, 0x70], [0xB0, 0x07, 0x30]]),
        ("inp500.midi.xml", &[]),
        ("mc7000.midi.xml", &[]),
    ];
    for (file, msgs) in live {
        let Ok(stock) = djsugar_controllers::Mapping::load(&res.join(file)) else {
            faults.push(format!("{name}: no {file}"));
            continue;
        };
        ui.edit_mapping(file, DjSugarMapping::from_stock(&stock));
        for m in msgs {
            ui.editor_hears(m);
        }
        ui.render(r);
        ui.render(r);
        let tag = file.split('.').next().unwrap_or(file).to_lowercase().replace([' ', '_'], "-");
        save(r, &out.join(format!("{name}-board-{tag}.png")));
        ui.key(Key::Escape, Mods::default());
    }
    // A controller learned from nothing: its wheel, a fader, play, then the wheel picked.
    ui.edit_mapping("DDJ", DjSugarMapping::new("My DDJ"));
    ui.render(r);
    save(r, &out.join(format!("{name}-editor-empty.png")));
    ui.tap("Ed(Guided)");
    for msg in [[0x90, 0x0B, 0x7F], [0x90, 0x0C, 0x7F], [0x90, 0x58, 0x7F], [0x90, 0x54, 0x7F], [0x96, 0x46, 0x7F]] {
        ui.editor_hears(&msg);
    }
    for n in 0..4u8 {
        ui.editor_hears(&[0x97, n, 0x7F]);
    }
    for msg in [[0x90, 0x10, 0x7F], [0xB0, 0x22, 0x41], [0x90, 0x36, 0x7F], [0xB0, 0x00, 0x40], [0xB0, 0x13, 0x40]] {
        ui.editor_hears(&msg);
    }
    ui.render(r);
    ui.render(r);
    save(r, &out.join(format!("{name}-editor-guided.png")));
    ui.tap("Ed(Guided)");
    ui.editor_hears(&[0xB0, 0x22, 0x3F]);
    ui.render(r);
    ui.render(r);
    save(r, &out.join(format!("{name}-editor-wheel.png")));
    ui.key(Key::Escape, Mods::default());
}

/// Whether a music video lies beside the tone, made when FFmpeg is there to make (and decode) it.
fn music_video() -> bool {
    std::env::var_os("DJSUGAR_MUSIC").is_some_and(|m| Path::new(&m).join("Shots - Tone.webm").is_file())
}
