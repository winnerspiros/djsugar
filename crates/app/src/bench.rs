//! Measures of the hot paths: allocations per tick and per painted frame, and the cost of a search.
//! The counting is per thread, so tests running beside each other do not spoil the numbers.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

#[allow(unsafe_code, reason = "a counting allocator must implement GlobalAlloc; it only hands on to System")]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|a| a.set(a.get() + 1));
        // SAFETY: the layout is passed on unchanged.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the pointer came from System with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let _ = ALLOCS.try_with(|a| a.set(a.get() + 1));
        // SAFETY: as for alloc and dealloc.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// How many allocations `f` made on this thread.
pub fn allocs(f: impl FnOnce()) -> u64 {
    let before = ALLOCS.with(Cell::get);
    f();
    ALLOCS.with(Cell::get) - before
}

#[cfg(test)]
mod tests {
    use super::allocs;
    use crate::state::{State, View};

    fn painter() -> sugar_ui::Painter {
        sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")))
    }

    fn many(s: &mut State, n: usize) {
        for i in 0..n {
            let path = std::path::PathBuf::from(format!("/music/a{}/song {i}.mp3", i % 97));
            let (title, artist) = (format!("Song number {i}"), format!("Artist {}", i % 300));
            s.entries.push(crate::library::file(path, &title, &artist, "music"));
        }
    }

    #[test]
    #[ignore = "a measure: prints allocations per tick and per frame"]
    fn allocations_per_tick_and_frame() {
        let (w, h, scale) = (1080.0, 2316.0, 2.6);
        for view in [View::Dj, View::Lib, View::Prepare] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = view;
            let mut p = painter();
            for _ in 0..5 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            let tick = allocs(|| s.tick());
            p.begin(scale);
            let frame = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
            println!("MEASURE {view:?}: {tick} allocations per tick at rest, {frame} per painted frame");
        }
    }

    #[test]
    #[ignore = "a measure: prints allocations per painted frame of the DJ views with songs on both decks"]
    fn allocations_per_frame_with_songs_loaded() {
        let (w, h, scale) = (2316.0, 1080.0, 2.6);
        for view in [View::Dj, View::Wave] {
            let mut s = State::new(None, |_| None, None, 48_000);
            many(&mut s, 2);
            s.view = view;
            for d in 0..2 {
                let frames: Box<[[f32; 2]]> =
                    (0..60 * 48_000).map(|n| [((n % 100) as f32 / 100.0 - 0.5) * 0.5; 2]).collect();
                let t = sugar_engine::Track::new(48_000, frames);
                let mut l = crate::state::Loaded::drawn(s.entries[d].clone(), 60, crate::lyrics::Lyrics::default());
                l.overview = (0..1024).map(|n| (n * 7 % 200) as u8).collect();
                l.detail = crate::state::bands(&t, crate::state::DETAIL_FRAMES);
                s.decks[d].loaded = Some(l);
            }
            let mut p = painter();
            for _ in 0..5 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            p.begin(scale);
            let frame = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
            println!("MEASURE {view:?} with songs on both decks: {frame} allocations per painted frame");
        }
    }

    /// A 20 000-song library, a 5000-row list playing at row 2500, the queue sheet open, 50 songs queued.
    fn long_list_playing() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        many(&mut s, 20_000);
        let rows: Vec<sugar_net::Hit> = (0..5000)
            .map(|i| sugar_net::Hit { id: format!("{i}"), title: format!("song {i}"), ..Default::default() })
            .collect();
        s.listen.online.open_list(
            "Liked",
            (crate::hub::Service::YouTube, "liked"),
            false,
            move |_: &mut dyn FnMut(Vec<sugar_net::Hit>) -> bool| Some(rows),
            0.0,
        );
        for _ in 0..2000 {
            s.listen.online.poll();
            if s.listen.online.page().is_some_and(|p| !p.loading) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let key = s.listen.online.page_key().expect("the list is open");
        s.listen.online.line =
            Some(crate::listen::online::Line { key, service: crate::hub::Service::YouTube, at: 2500, shuffle: None });
        let last = s.entries.len() - 1;
        s.decks[0].loaded = Some(crate::state::Loaded::drawn(s.entries[last].clone(), 60, Default::default()));
        s.listen.up_next = (0..50)
            .map(|i| match &s.entries[last - i].source {
                crate::library::Source::File(f) => crate::listen::Up::Track(f.to_string_lossy().into_owned()),
                crate::library::Source::Sample(n) => crate::listen::Up::Track(format!("sample:{n}")),
            })
            .collect();
        s.view = View::Lib;
        s.listen.open = true;
        s.listen.queue = true;
        s
    }

    #[test]
    fn a_long_list_playing_costs_a_frame_no_allocation_per_row() {
        let mut s = long_list_playing();
        let (w, h, scale) = (1080.0, 2316.0, 2.6);
        let mut p = painter();
        for (open, queue) in [(true, true), (true, false), (false, false)] {
            (s.listen.open, s.listen.queue) = (open, queue);
            for _ in 0..30 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            p.begin(scale);
            let frame = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
            assert!(frame < 60, "{frame} allocations a frame, player open {open}, queue open {queue}");
        }
    }

    #[test]
    #[ignore = "a measure: prints the cost per frame of the player with a long list, a big library and a long queue"]
    fn player_with_a_long_list_per_frame() {
        let mut s = long_list_playing();
        let (w, h, scale) = (1080.0, 2316.0, 2.6);
        let mut p = painter();
        for _ in 0..5 {
            s.tick();
            p.begin(scale);
            crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
        }
        p.begin(scale);
        let frame = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
        let at = std::time::Instant::now();
        for _ in 0..1000 {
            p.begin(scale);
            crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
        }
        let paint = at.elapsed().as_secs_f64();
        println!(
            "MEASURE parts: upcoming {} movable {} lined {} index {}",
            allocs(|| {
                std::hint::black_box(s.listen_upcoming(40));
            }),
            allocs(|| {
                std::hint::black_box(s.listen_movable());
            }),
            allocs(|| {
                std::hint::black_box(s.listen_lined_count(40));
            }),
            allocs(|| {
                std::hint::black_box(s.listen_index(0));
            })
        );
        s.listen.queue = false;
        for _ in 0..3 {
            p.begin(scale);
            crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
        }
        p.begin(scale);
        let shut = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
        s.listen.open = false;
        for _ in 0..3 {
            p.begin(scale);
            crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
        }
        p.begin(scale);
        let closed = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
        println!("MEASURE sheet shut: {shut} allocations; player closed: {closed} allocations");
        (s.listen.open, s.listen.queue) = (true, true);
        let at = std::time::Instant::now();
        for _ in 0..1000 {
            std::hint::black_box((s.listen_upcoming(60), s.listen_index(0), s.listen_movable()));
        }
        let lookups = at.elapsed().as_secs_f64();
        println!(
            "MEASURE player, 5000-row list, 20000 songs, 50 queued: {frame} allocations per painted frame, \
             {:.3} ms per painted frame, {:.3} ms of it in the queue and playing-song lookups",
            paint, lookups
        );
    }

    #[test]
    #[ignore = "a measure: prints allocations per painted frame of an artist's page"]
    fn artist_page_per_frame() {
        let mut s = State::new(None, |_| None, None, 48_000);
        let who = sugar_net::catalog::Artist {
            id: "1".into(),
            name: "Someone".into(),
            art: "https://pictures.invalid/someone".into(),
            fans: 12_345,
        };
        s.listen.online.pages.push(crate::listen::online::Page { who, ..Default::default() });
        let (r, pal) = (sugar_layout::Rect::new(0.0, 0.0, 415.0, 890.0), crate::listen::glass::Palette::default());
        let mut p = painter();
        for _ in 0..5 {
            p.begin(2.6);
            crate::listen::browse::artist(&mut p, &mut s, r, 0.0, pal);
        }
        p.begin(2.6);
        let frame = allocs(|| crate::listen::browse::artist(&mut p, &mut s, r, 0.0, pal));
        println!("MEASURE artist page: {frame} allocations per painted frame");
    }

    #[test]
    #[ignore = "a measure: prints allocations and time per painted frame of the long lists with 20000 tracks"]
    fn long_lists_per_frame() {
        let (w, h, scale) = (2316.0, 1080.0, 2.6);
        for view in [View::Dj, View::Prepare, View::Lib] {
            let mut s = State::new(None, |_| None, None, 48_000);
            many(&mut s, 20_000);
            s.search(String::new());
            s.view = view;
            let mut p = painter();
            for _ in 0..5 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            p.begin(scale);
            let t = std::time::Instant::now();
            let frame = allocs(|| crate::sugar::paint(&mut p, &mut s, w / scale, h / scale));
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!("MEASURE {view:?} with 20000 tracks: {frame} allocations, {ms:.2} ms per painted frame");
        }
    }

    #[test]
    #[ignore = "a measure: prints the time of a search and a sort over 20000 tracks"]
    fn search_twenty_thousand() {
        let mut s = State::new(None, |_| None, None, 48_000);
        many(&mut s, 20_000);
        s.search(String::new());
        let mut best = [f64::MAX; 3];
        for _ in 0..5 {
            let t = std::time::Instant::now();
            s.search("song 1".into());
            best[0] = best[0].min(t.elapsed().as_secs_f64() * 1e3);
            let t = std::time::Instant::now();
            s.search("zzqx".into());
            best[1] = best[1].min(t.elapsed().as_secs_f64() * 1e3);
            let t = std::time::Instant::now();
            s.resort();
            best[2] = best[2].min(t.elapsed().as_secs_f64() * 1e3);
        }
        let n = allocs(|| s.search("zzqx".into()));
        s.playlists
            .push(("big".into(), (0..2000).map(|i| format!("/music/a{}/song {}.mp3", i * 9 % 97, i * 9)).collect()));
        s.shelf = crate::state::Shelf::Playlist(s.playlists.len() - 1);
        let t = std::time::Instant::now();
        let m = allocs(|| s.search(String::new()));
        let list = t.elapsed().as_secs_f64() * 1e3;
        assert_eq!(s.shown.len(), 2000);
        println!("MEASURE playlist of 2000 in 20000: {list:.1} ms, {m} allocations");
        println!(
            "MEASURE search 20000: {:.2} ms many hits, {:.2} ms none, {:.2} ms sort, {n} allocations on a miss",
            best[0], best[1], best[2]
        );
    }

    // Springs step a set step a frame under test, but fades and timers keep the wall clock: each frame waits a little.
    #[test]
    #[ignore = "a measure: prints how many frames each view draws before it rests"]
    fn rests_after_input_on_every_view() {
        for view in [View::Ctl, View::Dj, View::Lib, View::Wave, View::Fx, View::Stream, View::Prepare] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = view;
            s.view_at = None;
            let mut p = painter();
            let mut frames = 0;
            while frames < 600 {
                s.tick();
                p.begin(1.0);
                crate::sugar::paint(&mut p, &mut s, 1280.0, 800.0);
                if !s.animating() {
                    break;
                }
                frames += 1;
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            println!("MEASURE {view:?} rests after {frames} frames");
            assert!(frames < 600, "{view:?} kept asking for frames: {:?}", s.listen.kept_by());
        }
    }
}
