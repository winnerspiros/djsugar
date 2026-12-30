//! Desktop Linux: each display a screen is sent to gets a window filling that monitor, fed on a thread of its own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sugar_shell::out::{Monitor, Shown};

use super::Frame;
use super::display::{self, Found};

#[derive(Debug, Default)]
struct Open {
    monitors: Vec<Monitor>,
    listed: Option<Instant>,
    running: Vec<(u32, Arc<AtomicBool>)>,
}

static OPEN: Mutex<Open> = Mutex::new(Open { monitors: Vec::new(), listed: None, running: Vec::new() });

pub fn step() {
    let mut o = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if o.listed.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
        o.listed = Some(Instant::now());
        o.monitors = sugar_shell::out::monitors().unwrap_or_default();
        let found = o.monitors.iter().map(|m| Found { name: m.name.clone(), size: (m.size.0.into(), m.size.1.into()) });
        display::set_found(found.collect());
    }
    let wanted = display::wanted();
    o.running.retain(|(n, stop)| {
        let keep = wanted.iter().any(|w| w.0 == *n) && !stop.load(Ordering::Relaxed);
        stop.store(!keep, Ordering::Relaxed);
        keep
    });
    for (n, _) in wanted {
        let Some(m) = o.monitors.get(n as usize).cloned() else { continue };
        if o.running.iter().any(|r| r.0 == n) {
            continue;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let held = stop.clone();
        let spawned = std::thread::Builder::new().name(format!("display {n}")).spawn(move || run(&m, n, &held));
        if spawned.is_ok() {
            o.running.push((n, stop));
        }
    }
}

fn run(m: &Monitor, n: u32, stop: &AtomicBool) {
    let win = match Shown::open(m) {
        Ok(w) => w,
        Err(e) => {
            crate::log::note(&format!("display {} ({}) could not be opened: {e}", n + 1, m.name));
            stop.store(true, Ordering::Relaxed);
            return;
        }
    };
    let (mut f, mut bytes) = (Frame::default(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        if display::take(n, &mut f).is_some() {
            let (w, h) = win.size();
            scaled(&f, (w, h), &mut bytes);
            let shown = sugar_shell::Frame { bytes: &bytes, stride: w as usize * 4, width: w, height: h };
            if win.show(&shown).is_err() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// `f` stretched whole onto `w` by `h` in the window's blue-green-red order, black around it.
fn scaled(f: &Frame, (w, h): (u32, u32), out: &mut Vec<u8>) {
    out.clear();
    out.resize((w * h * 4) as usize, 0);
    let [x0, y0, fw, fh] = display::fit((f.w, f.h), (w, h));
    let (x0, y0, fw, fh) = (x0 as u32, y0 as u32, (fw as u32).max(1), (fh as u32).max(1));
    for y in 0..fh.min(h - y0) {
        let sy = y * f.h / fh;
        for x in 0..fw.min(w - x0) {
            let [r, g, b, _] = f.get(x * f.w / fw, sy);
            let i = (((y0 + y) * w + x0 + x) * 4) as usize;
            out[i..i + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_stretched_onto_the_monitor_in_its_byte_order_with_bars_beside() {
        let mut f = Frame::new(2, 1);
        f.clear([10, 20, 30]);
        let mut out = Vec::new();
        scaled(&f, (4, 4), &mut out);
        assert_eq!(&out[..4], [0, 0, 0, 0], "a bar above");
        let middle = ((4 + 1) * 4) as usize;
        assert_eq!(&out[middle..middle + 4], [30, 20, 10, 255]);
    }
}
