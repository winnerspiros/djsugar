//! The SONG section drawn: its few buttons, the overview, the ruler and tempo lane, the tracks, and the clips with
//! what is inside them.

use super::playlist::{CLIP_TITLE, Hold, SNAPS_OF_SONG, Sg, TOOLS_OF_SONG, Tr, tempo_text};
use super::playlist_menu::{Menu, roomy, tint};
use super::*;
use crate::create::look;
use crate::create::{Pattern, Point};
use djsugar_studio::automation::Ease;

/// The overview strip's height, and the strip of the chosen clip's knobs under the song.
const OVERVIEW: f32 = 22.0;
const KNOBS_ROW: f32 = 60.0;

/// Where a clip drawn in `r` draws its line: under its title.
pub(super) fn inside(r: Rect) -> Rect {
    Rect::new(r.x, r.y + CLIP_TITLE + 3.0, r.w, (r.h - CLIP_TITLE - 6.0).max(4.0))
}

/// The handle that bends the line after point `k`: its share along the clip and its level, half way to the next.
pub(super) fn bend_at(points: &[Point], k: usize) -> Option<(f32, f32)> {
    let (a, b) = (points.get(k)?, points.get(k + 1)?);
    if a.ease == Ease::Hold || b.at - a.at < 1e-4 || a.level == b.level {
        return None;
    }
    Some(((a.at + b.at) * 0.5, a.level + (b.level - a.level) * a.ease.at(0.5)))
}

impl Create {
    /// The song's buttons: the tool, the snap and what is placed first, then the lists behind the rest.
    fn song_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let menu = |m: Menu| Cr::Song(Sg::Menu(m));
        let tool = TOOLS_OF_SONG.iter().find(|t| t.1 == self.list.tool).map_or("Draw", |t| t.0);
        let snap = format!("Snap {}", SNAPS_OF_SONG[self.list.snap].0);
        let place = match self.place {
            0 => self.project.patterns[self.pattern].name.clone(),
            1 => self.picked.as_ref().map_or("Pick a sound".into(), |p| p.0.clone()),
            2 => self.knob_name(self.target()),
            _ => s.lights.sfx.engine.devices().get(self.cue).map_or("No FX device".into(), |d| d.name.clone()),
        };
        let place: String = place.chars().take(16).collect();
        let arr = match &self.naming {
            Some((Named::Arrangement(_), text)) => format!("{text}|"),
            _ => self.project.arrangements[self.project.arrangement].name.clone(),
        };
        let open = self.list.menu;
        let lit = |m: Menu| open == Some(m);
        let mut items: Vec<(&str, bool, Cr)> =
            vec![(tool, true, menu(Menu::Tool)), (&snap, lit(Menu::Snap), menu(Menu::Snap))];
        items.push((&place, lit(Menu::Place), menu(Menu::Place)));
        if self.clip.is_some() {
            items.push(("Clip", lit(Menu::Clip), menu(Menu::Clip)));
        }
        items.push(("Launch", self.launch, Cr::Launch));
        if self.launch {
            items.push(("Sync", lit(Menu::Launch), menu(Menu::Launch)));
        }
        items.push(("Loop", self.project.looped.is_some(), Cr::Loop));
        if self.clip.and_then(|i| self.project.clips.get(i)).is_some_and(|c| matches!(c.kind, Kind::Audio(_))) {
            items.push(("Edit", false, Cr::Edit(edit::Ed::Clip)));
        }
        if self.has_takes() {
            items.push(("Takes", self.rec.lanes.open, Cr::Rec(record::Rc::Takes)));
        }
        items.push(("Record", self.rec.open, Cr::Rec(record::Rc::Open)));
        items.extend([
            ("Time", lit(Menu::Time), menu(Menu::Time)),
            ("View", lit(Menu::Look), menu(Menu::Look)),
            (&arr, lit(Menu::Arrangement), menu(Menu::Arrangement)),
            ("Build", lit(Menu::Build), menu(Menu::Build)),
        ]);
        self.tool_row(p, s, r, &items).1
    }

    pub(super) fn playlist(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let top = self.song_bar(p, s, r);
        let room = roomy(r);
        (self.list.roomy, self.list.tall) = (room, r.h >= 520.0);
        let over = if room { OVERVIEW } else { 0.0 };
        let head = RULER;
        let lane = TEMPO_ROW;
        let low = if self.clip_knobs_shown() && self.clip.is_some() { KNOBS_ROW } else { 0.0 };
        // Track names down the left, as wide as the screen can spare.
        let names_w = match r.w {
            _ if room => 136.0,
            w if w >= 1000.0 => 112.0,
            _ => 92.0,
        };
        let above = top + over + head + lane;
        let g = Rect::new(r.x + names_w, r.y + above, r.w - names_w, (r.h - above - low).max(self.list.row));
        self.bars.areas[2] = Rect::new(r.x, g.y, r.w, g.h);
        // Upright on a phone it opens far enough out for four bars or so to be seen.
        if !std::mem::replace(&mut self.list.seen, true) && g.w < 400.0 {
            self.song_px = self.song_px.min(g.w / (4.4 * self.project.bar_steps().max(1) as f32));
        }
        // The tracks scroll a whole one at a time and a whole number of them fills the view, each a little taller
        // or lower than picked, so none is ever drawn half over the ruler or off the end.
        let fit = (g.h / self.list.row).round().max(1.0);
        let row = g.h / fit;
        let used = self.project.clips.iter().map(|c| c.track + 2).max().unwrap_or(0);
        let tracks = used.max(self.project.tracks.len() + 1).max(fit as usize);
        let (top_track, tracks) = self.lay_tracks(tracks, row, g.h);
        self.lanes = Grid { r: g, px: self.song_px, x0: self.song_x, row };
        let (song_x, song_px) = (self.song_x, self.song_px);
        let sx = move |step: f32| g.x + (step - song_x) * song_px;
        let ruler = Rect::new(g.x, g.y - head - lane, g.w, head);
        self.ruler = ruler;
        let floor = g.y + g.h;
        p.rect(r.x, ruler.y, r.w, floor - ruler.y, 0.0, look::GROUND);
        p.rect(r.x, ruler.y, r.w, head, 0.0, kit::INK2);
        if room {
            self.overview(p, s, Rect::new(g.x, r.y + top, g.w - 4.0, over - 4.0));
        }
        // Bars as the metre lane has them: every other a shade lighter, beats faint, every fourth strongest.
        let end = (self.song_x + g.w / self.song_px).ceil() as i64 + 1;
        let beats = self.project.beats(0, end.max(1));
        let mut bars = std::mem::take(&mut self.bars.starts);
        bars.clear();
        bars.extend(beats.iter().filter(|b| b.1).map(|b| b.0));
        let mut line = std::mem::take(&mut self.bars.line);
        let size = |k: usize| bars.get(k + 1).map_or(i64::from(self.project.bar_steps()), |z| z - bars[k]) as f32;
        // Far out, only every 4th, 16th, 64th bar has room for its line and number.
        let mut every = 1;
        while self.song_px * size(0) * (every as f32) < 28.0 {
            every *= 4;
        }
        for (k, &a) in bars.iter().enumerate() {
            let (x0, x1) = (sx(a as f32).max(g.x), sx(a as f32 + size(k)).min(g.x + g.w));
            if x1 <= g.x {
                continue;
            }
            if every <= 4 && k % 2 == 1 && x1 > x0 {
                p.rect(x0, g.y, x1 - x0, g.h, 0.0, look::ROW_OUT);
            }
            let lx = sx(a as f32);
            if lx >= g.x && k % every == 0 {
                let strong = k % (4 * every) == 0 || every == 1 && k % 4 == 0;
                p.rect(lx, g.y, 1.0, g.h, 0.0, if strong { look::BAR } else { look::BEAT });
                p.rect(lx, ruler.y + head - 12.0, 1.0, 12.0, 0.0, look::BAR);
                look::ruled(p, (lx + 5.0, ruler.y + head - 5.0), strong, number(&mut line, k + 1));
            }
        }
        let beat = 16.0 / f32::from(self.project.sig_at(self.song_x as u32).1.max(1));
        if self.song_px * beat >= 10.0 {
            for &(b, bar) in &beats {
                let bx = sx(b as f32);
                if !bar && bx > g.x && bx < g.x + g.w {
                    p.rect(bx, g.y, 1.0, g.h, 0.0, look::SIXTEENTH);
                    p.rect(bx, ruler.y + head - 5.0, 1.0, 5.0, 0.0, look::BEAT);
                }
                // Close in, the steps between them.
                if self.song_px >= 14.0 {
                    for k in 1..beat as i64 {
                        let kx = sx((b + k) as f32);
                        if kx > g.x && kx < g.x + g.w {
                            p.rect(kx, g.y, 1.0, g.h, 0.0, fade(look::SIXTEENTH, 0x90));
                        }
                    }
                }
            }
        }
        self.tempo_lane(p, s, Rect::new(r.x, g.y - lane, r.w, lane), g.x);
        // Rows: a hairline under each, the chosen clip's track lit.
        let picked = self.clip.and_then(|i| self.project.clips.get(i)).map(|c| c.track);
        let shown = (top_track..tracks).map(|t| (t, self.track_box(t))).filter(|b| b.1.1 > 0.0);
        let shown: Vec<(usize, (f32, f32))> = shown.take_while(|b| b.1.0 < floor - 0.5).collect();
        for &(t, (y, h)) in &shown {
            if picked == Some(t) {
                p.rect(g.x, y, g.w, h.min(floor - y), 0.0, fade(TEXT, 0x02));
            }
            if y + h < floor {
                p.rect(r.x, y + h - 1.0, r.w, 1.0, 0.0, look::SIXTEENTH);
            }
        }
        // The loop region: a bar across the ruler with a handle at each end and a line down from each.
        if let Some((a, b)) = self.project.looped {
            let (x0, x1) = (sx(a as f32).max(g.x), sx(b as f32).min(g.x + g.w));
            if x1 > x0 {
                p.rect(x0, ruler.y + 17.0, x1 - x0, 3.0, 1.5, LOOP);
                for e in [sx(a as f32), sx(b as f32)] {
                    if e >= g.x && e <= g.x + g.w {
                        p.rect(e - 2.0, ruler.y + 14.0, 4.0, 9.0, 2.0, LOOP);
                        p.rect(e - 0.5, g.y, 1.0, g.h, 0.0, fade(LOOP, 0x60));
                    }
                }
            }
        }
        hit(s, g, Target::Create(Cr::Lane));
        for &(t, (y, h)) in &shown {
            let b = Rect::new(r.x, y, names_w - 1.0, (h - 1.0).min(floor - y));
            self.track_head(p, s, b, t, picked == Some(t));
        }
        p.rect(g.x - 1.0, ruler.y, 1.0, floor - ruler.y, 0.0, kit::INK0);
        (self.bars.starts, self.bars.line) = (bars, line);
        let solo = self.project.tracks.iter().any(|t| t.solo);
        let now = self.playhead().filter(|_| self.what() == What::Launched);
        // Each pattern looked at once for all its clips.
        for (n, pat) in self.project.patterns.iter().enumerate() {
            if self.list.looks.get(&n).is_none_or(|l| l.of != *pat) {
                self.list.looks.insert(n, Look::new(pat));
            }
        }
        // The chosen clips last, over what they lie on. Out of the project while they are drawn, so none is copied.
        let clips = std::mem::take(&mut self.project.clips);
        for front in [false, true] {
            for (i, c) in clips.iter().enumerate() {
                let chosen = self.clip == Some(i) || self.list.sel.binary_search(&i).is_ok();
                let (cx, cw) = (sx(c.at_ticks() as f32 / STEP as f32), c.len_ticks() as f32 / STEP as f32 * song_px);
                let (cy, ch) = self.track_box(c.track);
                if chosen != front || cx + cw < g.x || cx > g.x + g.w || cy < g.y - 0.5 || cy + 1.0 >= floor {
                    continue;
                }
                if ch <= 0.0 {
                    self.folded_look(p, c, (cx, cw, cy));
                    continue;
                }
                let track = self.project.tracks.get(c.track);
                let off = track.is_some_and(|t| t.mute) || solo && !track.is_some_and(|t| t.solo);
                let quiet = c.mute || off || self.launch && !c.launched;
                self.clip_face(p, s, (i, c), (cx, cw, cy, ch), (chosen, quiet), now);
            }
        }
        self.project.clips = clips;
        // Section markers: a flag in the ruler and a faint line down the song; in performance mode each is a button.
        for (i, m) in self.project.markers.iter().enumerate() {
            let mx = sx(m.at as f32);
            if mx >= g.x && mx < g.x + g.w {
                let name = match &self.naming {
                    Some((Named::Marker(n), text)) if *n == i => format!("{text}|"),
                    _ => m.name.clone(),
                };
                p.rect(mx, g.y, 1.0, g.h, 0.0, fade(MARK, 0x40));
                look::flag(p, (mx, ruler.y), head, MARK, self.launch.then_some(Icon::Play), &name);
            }
        }
        let cx = sx(self.cursor as f32);
        if cx >= g.x && cx < g.x + g.w {
            look::cursor(p, cx, ruler.y + head - 11.0, 11.0);
        }
        hit(s, ruler, Target::Create(Cr::Ruler));
        if let Some(at) = self.playhead().filter(|_| self.what() == What::Song) {
            let lx = sx(at);
            if lx >= g.x && lx <= g.x + g.w {
                look::head(p, lx, ruler.y, floor - ruler.y);
            }
        }
        self.hold_look(p, g);
        if low > 0.0 {
            self.draw_knobs(p, s, Rect::new(r.x, floor, r.w, low));
        }
        self.draw_menu(p, s, r);
    }

    /// The whole song in a strip, a line a clip, with the part on the screen framed; dragged, it moves there.
    fn overview(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.list.overview = r;
        p.rect(r.x, r.y, r.w, r.h, 4.0, kit::INK0);
        let per = r.w / self.song_end();
        let tracks = self.project.clips.iter().map(|c| c.track + 1).max().unwrap_or(1).max(4) as f32;
        let h = (r.h - 4.0) / tracks;
        for c in &self.project.clips {
            let own = tint(c.colour);
            let ink = if own == 0 { kind_ink(&c.kind) } else { own };
            let w = (c.len as f32 * per - 0.5).max(1.0);
            let ink = fade(ink, if c.mute { 0x40 } else { 0xb0 });
            p.rect(r.x + c.at as f32 * per, r.y + 2.0 + c.track as f32 * h, w, (h - 0.5).max(1.0), 0.5, ink);
        }
        let (a, w) = (self.song_x * per, self.lanes.r.w / self.song_px * per);
        let a = a.min(r.w - 4.0);
        p.outlined(r.x + a, r.y, w.clamp(4.0, r.w - a), r.h, 4.0, fade(TEXT, 0x05), 1.0, fade(TEXT, 0x50));
        if let Some(at) = self.playhead().filter(|_| self.what() == What::Song) {
            p.rect(r.x + (at * per).min(r.w - 1.0), r.y, 1.5, r.h, 0.0, SUGAR);
        }
        hit(s, r, Target::Create(Cr::Song(Sg::Overview)));
    }

    /// Lays `tracks` tracks out from the first one shown, each `row` tall by its own size and those of a folded
    /// group with no height at all; gives that first one and how many there are, with as many more as fill the view.
    /// They scroll a whole track at a time.
    fn lay_tracks(&mut self, least: usize, row: f32, room: f32) -> (usize, usize) {
        let mut tops = std::mem::take(&mut self.list.tops);
        tops.clear();
        let (mut y, mut folded) = (0.0f32, false);
        for t in 0.. {
            if t >= least && y > room - 0.5 {
                break;
            }
            tops.push(y);
            let track = self.project.tracks.get(t);
            if !track.is_some_and(|t| t.under) {
                folded = track.is_some_and(|t| t.folded);
            } else if folded {
                continue;
            }
            y += row * f32::from(track.map_or(100, |t| t.size)) / 100.0;
        }
        let tracks = tops.len();
        tops.push(y);
        let per = row / self.list.row;
        // The last tracks end at the view's end, or as near over it as a whole one allows.
        let last = tops.partition_point(|&t| y - t > room + 0.5).min(tracks.saturating_sub(1));
        self.scroll[2] = self.scroll[2].min(tops[last] / per);
        let at = self.scroll[2] * per;
        let near = tops.partition_point(|&t| t <= at + row * 0.5).saturating_sub(1).min(last);
        // Of tracks starting at one height the first is the one with any.
        let first = tops.partition_point(|&t| t < tops[near]);
        let from = tops[first];
        tops.iter_mut().for_each(|t| *t -= from);
        self.list.tops = tops;
        (first, tracks)
    }

    /// A clip of a group folded away: a thin bar along the foot of its head's row.
    fn folded_look(&self, p: &mut Painter, c: &Clip, (cx, cw, cy): (f32, f32, f32)) {
        let g = self.lanes.r;
        let own = tint(c.colour);
        let ink = if own == 0 { kind_ink(&c.kind) } else { own };
        let (a, b) = (cx.max(g.x), (cx + cw).min(g.x + g.w));
        if cy - 5.0 > g.y && b > a {
            p.rect(a + 0.5, cy - 5.0, (b - a - 1.0).max(1.0), 3.0, 1.0, fade(ink, 0xa0));
        }
    }

    /// What track `t` is called: its own name, or its first clip's, or its number.
    pub(super) fn track_name(&self, t: usize) -> String {
        let track = self.project.track(t);
        if !track.name.is_empty() {
            return track.name;
        }
        let first = (0..self.project.clips.len()).filter(|&i| self.project.clips[i].track == t);
        first.min_by_key(|&i| self.project.clips[i].at).map_or(format!("Track {}", t + 1), |i| self.clip_name(i))
    }

    /// Track `t`'s name, number and light at the left; an unnamed one goes by its first clip. A track in a group
    /// stands in from the edge, and its head has the arrow that folds the group.
    fn track_head(&self, p: &mut Painter, s: &mut State, r: Rect, t: usize, lit: bool) {
        let track = self.project.track(t);
        let first = self.project.clips.iter().filter(|c| c.track == t).min_by_key(|c| c.at);
        let look = first.map(|c| self.clip_look(s, c));
        let own = tint(track.colour);
        let ink = if own != 0 { own } else { look.as_ref().map_or(kit::LINE, |l| l.1) };
        let name = match (&self.naming, look) {
            (Some((Named::Track(n), text)), _) if *n == t => Cow::Owned(format!("{text}|")),
            _ if !track.name.is_empty() => Cow::Borrowed(track.name.as_str()),
            (_, Some(l)) => l.0,
            _ => Cow::Borrowed(""),
        };
        p.rect(r.x, r.y, r.w, r.h, 0.0, if lit { kit::INK3 } else { kit::INK2 });
        if r.h < 24.0 {
            return;
        }
        let under = |t: usize| self.project.tracks.get(t).is_some_and(|t| t.under);
        let head = !track.under && under(t + 1);
        // A group's own line down its side, and the arrow at its head: down while open, right while folded.
        let mut x = r.x;
        if track.under {
            p.rect(r.x + 5.0, r.y, 1.0, r.h + 1.0, 0.0, kit::TEXT3);
            x += 7.0;
        }
        p.rect(x + 5.0, r.y + 8.0, 3.0, r.h - 16.0, 1.5, ink);
        let named = first.is_some() || !track.name.is_empty();
        let st = Style { colour: if named && !track.mute { TEXT } else { kit::TEXT3 }, ..BODY };
        let mid = r.y + r.h * 0.5;
        let x = x + 13.0;
        let wide = r.w - (x - r.x) - 29.0;
        let number = format!("{}", t + 1);
        // A name too long for one line has the second one too, and an empty track is only its number.
        let split = name.rfind(' ').filter(|_| r.h > 36.0 && !head && !track.fixed && p.text_width(st, &name) > wide);
        if name.is_empty() {
            p.text_in(x, mid + 4.0, wide, kit::CAPTION, &number);
        } else if let Some(at) = split {
            p.text_in(x, mid - 3.0, wide, st, &name[..at]);
            p.text_in(x, mid + 13.0, wide, st, &name[at + 1..]);
        } else {
            p.text_in(x, if r.h > 36.0 { mid - 2.0 } else { mid + 4.0 }, wide, st, &name);
        }
        if r.h > 36.0 && split.is_none() && !name.is_empty() {
            let strip = self.project.strips.get(track.strip).filter(|_| track.strip > 0);
            let sub = strip.map_or_else(|| number.clone(), |x| format!("{number} to {}", x.name));
            let lock = if track.fixed { "  locked" } else { "" };
            let sub = if head { format!("     {sub}{lock}") } else { format!("{sub}{lock}") };
            p.text_in(x, mid + 12.0, wide, kit::CAPTION, &sub);
            if head {
                let (ax, ay) = (x, mid + 8.5);
                let arrow = match track.folded {
                    true => [(ax, ay - 4.0), (ax, ay + 4.0), (ax + 5.0, ay)],
                    false => [(ax - 1.0, ay - 2.5), (ax + 7.0, ay - 2.5), (ax + 3.0, ay + 3.0)],
                };
                p.tri(arrow, 0.5, TEXT);
            }
        }
        // An empty track with no name has nothing to light: its light comes with its first clip, or when it is
        // muted or soloed ahead of one.
        if named || track.mute || track.solo {
            look::light(p, r.x + r.w - 16.0, mid, if named { ink } else { kit::TEXT3 }, !track.mute, track.solo);
        }
        hit(s, r, Target::Create(Cr::Song(Sg::Header(t as u16))));
        let light = Rect::new(r.x + r.w - 34.0, r.y, 34.0, r.h);
        hit(s, light, Target::Create(Cr::Song(Sg::Light(t as u16))));
        if head && r.h > 36.0 {
            let fold = Rect::new(r.x, r.y + r.h * 0.5, (r.w - 34.0) * 0.5, r.h * 0.5);
            hit(s, fold, Target::Create(Cr::Song(Sg::Track(t as u16, Tr::Fold))));
        }
    }

    /// A clip: a tinted body with what is inside drawn in it, a solid title bar, a lit edge when chosen.
    fn clip_face(
        &mut self,
        p: &mut Painter,
        s: &State,
        (i, c): (usize, &Clip),
        (cx, cw, cy, row): (f32, f32, f32, f32),
        (chosen, quiet): (bool, bool),
        now: Option<f32>,
    ) {
        let g = self.lanes.r;
        let (name, colour) = self.clip_look(s, c);
        let name = match &self.naming {
            Some((Named::Clip(n), text)) if *n == i => format!("{text}|"),
            _ => name.into_owned(),
        };
        let left = cx.max(g.x);
        let right = (cx + cw).min(g.x + g.w);
        let b = Rect::new(left + 0.5, cy + 2.0, (right - left - 1.5).max(1.0), (row - 5.0).min(g.y + g.h - cy - 2.0));
        // Far out there is room for neither a name nor what is inside.
        if b.w < 5.0 || b.h < CLIP_TITLE + 6.0 {
            p.rect(b.x, b.y, b.w, b.h, 2.0, look::mix(kit::INK2, colour, if quiet { 0.3 } else { 0.75 }));
            return;
        }
        look::clip(p, b, colour, chosen, quiet);
        let (words, ink) = look::clip_inks(colour, quiet);
        let whole = inside(Rect::new(cx, cy + 2.0, cw, row - 5.0));
        let body = Rect::new(b.x + 1.0, whole.y, b.w - 2.0, whole.h);
        if whole.y + whole.h <= g.y + g.h {
            match &c.kind {
                Kind::Pattern(n) => {
                    if let Some(l) = self.list.looks.get(n) {
                        l.draw(p, body, (cx, self.song_px), c, ink);
                    }
                }
                Kind::Automation { points, .. } => {
                    let point = (chosen && self.list.sel.is_empty()).then_some(self.list.point);
                    line_look(p, (whole, body), points, if point.is_some() { look::HEAD } else { ink }, point);
                }
                Kind::Audio(path) => {
                    let (peaks, bpm) = self.list.waves.get(path, c.fit);
                    if let Some(w) = peaks {
                        let per = playlist_wave::frames_per_step(&self.project, c, &w, bpm);
                        playlist_wave::draw(p, body, (cx, self.song_px), c, &w, per, ink);
                    } else if body.w > 90.0 {
                        let (text, ink) = match self.list.waves.lost(path) {
                            true => ("Its file is not there", kit::REC),
                            false => ("Reading its file...", kit::TEXT2),
                        };
                        p.text_in(
                            body.x + 8.0,
                            body.y + body.h * 0.5 + 3.5,
                            body.w - 12.0,
                            Style { colour: ink, ..SMALL },
                            text,
                        );
                    }
                    self.audio_look(p, b, body, (cx, cw), c, ink, chosen);
                }
                Kind::Cue(_) => kit::icon(p, (body.x + 12.0, body.y + body.h * 0.5), 7.0, Icon::Launch, ink),
            }
        }
        let mut nx = b.x + 9.0;
        if c.launched {
            kit::icon(p, (nx + 3.0, b.y + 7.5), 4.0, Icon::Play, words);
            nx += 11.0;
            match now.and_then(|t| self.list.perf.since(c.track, t)) {
                // Waiting for its bar it blinks with the beat, then fills as it plays round.
                Some(t) if t < 0.0 && t.rem_euclid(4.0) < 2.0 => p.outlined(b.x, b.y, b.w, b.h, 4.0, 0, 2.0, TEXT),
                Some(t) if t >= 0.0 => {
                    let f = (t % c.len.max(1) as f32) / c.len.max(1) as f32;
                    p.rect(b.x, b.y + b.h - 3.0, b.w * f, 3.0, 1.5, TEXT);
                }
                _ => {}
            }
        }
        if c.group > 0 {
            let dot = tint((c.group % (COLOURS.len() as u32 - 1)) as u8 + 1);
            p.rect(b.x + b.w - 9.0, b.y + 4.0, 6.0, 6.0, 3.0, dot);
        }
        // Narrower than this a name is a letter and dots: what is inside says more.
        if b.w >= 40.0 {
            let st = Style { colour: words, ..look::CLIP_NAME };
            p.text_in(nx, b.y + 11.0, b.w - (nx - b.x) - if c.group > 0 { 12.0 } else { 4.0 }, st, &name);
        }
    }

    /// What the finger is drawing over the song: a box of clips, or the line a cut will fall on.
    fn hold_look(&self, p: &mut Painter, g: Rect) {
        let grid = self.lanes;
        let x = |tick: f32| (g.x + (tick / STEP as f32 - grid.x0) * grid.px).clamp(g.x, g.x + g.w);
        let y = |t: f32| {
            let (top, h) = self.track_box(t.max(0.0) as usize);
            (top + t.max(0.0).fract() * h).clamp(g.y, g.y + g.h)
        };
        match self.list.hold {
            Some(Hold::Lasso { from, to, .. }) => {
                let (x0, x1) = (x(from.0.min(to.0)), x(from.0.max(to.0)));
                let (y0, y1) = (y(from.1.min(to.1)), y(from.1.max(to.1)));
                p.outlined(x0, y0, x1 - x0, y1 - y0, 3.0, fade(SUGAR, 0x20), 1.0, SUGAR);
            }
            Some(Hold::Slice { tick, from, to }) => {
                let (y0, y1) = (y(from.min(to) as f32), y(from.max(to) as f32 + 1.0));
                p.rect(x(tick as f32) - 0.75, y0, 1.5, y1 - y0, 0.0, kit::REC);
                for e in [y0, y1 - 4.0] {
                    p.rect(x(tick as f32) - 3.0, e, 6.0, 4.0, 1.0, kit::REC);
                }
            }
            _ => {}
        }
        // What it comes to, over the finger that would hide it.
        if let Some(text) = self.hold_words() {
            let w = p.text_width(BODY, &text) + 2.0 * kit::S3;
            let (fx, fy) = self.list.at;
            let bx = (fx - w * 0.5).clamp(g.x, (g.x + g.w - w).max(g.x));
            let by = if fy - 62.0 > g.y - 30.0 { fy - 62.0 } else { fy + 34.0 };
            p.layer();
            p.outlined(bx, by, w, 28.0, kit::R2, kit::INK4, 1.0, kit::LINE);
            p.text(bx + kit::S3, by + 18.5, BODY, &text);
        }
    }

    /// Where a sound of so many steps carried to `at` would go, drawn on the song, and that in words.
    pub(super) fn drop_look(&self, p: &mut Painter, steps: u32, at: (f32, f32)) -> String {
        let (from, track) = self.drop_spot(at);
        let name = self.track_name(track);
        if !self.free(track) {
            return format!("{name} is locked");
        }
        let g = self.lanes;
        let x = |step: f32| (g.r.x + (step - g.x0) * g.px).clamp(g.r.x, g.r.x + g.r.w);
        let start = from as f32 / STEP as f32;
        let (y, h) = self.track_box(track);
        let (a, b, low) = (x(start), x(start + steps.max(1) as f32), (y + h).min(g.r.y + g.r.h));
        p.outlined(a, y + 2.0, (b - a).max(3.0), (low - y - 5.0).max(3.0), 4.0, fade(SUGAR, 0x30), 1.5, SUGAR);
        format!("{}, {name}", self.place_words(from))
    }

    /// The song's tempo lane in `r` (the song from `x`): its curve, points and metre changes, named at the left.
    fn tempo_lane(&mut self, p: &mut Painter, s: &mut State, r: Rect, x: f32) {
        let (pr, px, x0) = (&self.project, self.song_px, self.song_x);
        let lane = Rect::new(x, r.y, r.w - (x - r.x), r.h);
        self.touch.tempo_lane = lane;
        look::lane(p, r);
        let y = |bpm: f32| lane.y + lane.h - 3.0 - (bpm - TEMPO_LO) / (TEMPO_HI - TEMPO_LO) * (lane.h - 6.0);
        let y = |bpm: f32| y(bpm).clamp(lane.y + 2.0, lane.y + lane.h - 2.0);
        // Ramps are straight between the points, so the curve is a line from each to the next.
        let right = x0 + lane.w / px;
        let mut knots: Vec<f32> = pr.tempo.iter().map(|q| q.0 as f32).filter(|&t| t > x0 && t < right).collect();
        knots.insert(0, x0);
        knots.push(right);
        let at = |t: f32| (lane.x + (t - x0) * px, y(pr.bpm_at(t)));
        for w in knots.windows(2) {
            p.line(at(w[0]), at(w[1]), 1.5, fade(TEMPO, 0xc0));
        }
        for &(step, bpm) in &pr.tempo {
            let qx = lane.x + (step as f32 - x0) * px;
            if qx >= lane.x - 4.0 && qx <= lane.x + lane.w {
                p.outlined(qx - 4.0, y(bpm) - 4.0, 8.0, 8.0, 4.0, kit::INK1, 2.0, TEMPO);
                p.text(qx + 7.0, lane.y + 11.0, Style { colour: TEMPO, ..kit::CAPTION }, &tempo_text(bpm));
            }
        }
        for &(step, (n, d)) in &pr.metre {
            let mx = lane.x + (step as f32 - x0) * px;
            if mx >= lane.x && mx < lane.x + lane.w {
                p.rect(mx, lane.y, 2.0, lane.h, 0.0, MARK);
                p.text(mx + 5.0, lane.y + lane.h - 5.0, Style { colour: MARK, ..kit::CAPTION }, &format!("{n}/{d}"));
            }
        }
        let (bpm, sig) = (pr.bpm_at(self.cursor as f32), pr.sig_at(self.cursor));
        p.text(r.x + 13.0, r.y + 13.0, kit::CAPTION, "Tempo");
        let now = Style { colour: DIM, ..kit::CAPTION };
        p.text(r.x + 13.0, r.y + 25.0, now, &format!("{bpm:.0}   {}/{}", sig.0, sig.1));
        hit(s, lane, Target::Create(Cr::TempoLane));
    }

    /// An audio clip's takes as lanes along its floor, its fades on their curve, and their handles when chosen.
    #[allow(clippy::too_many_arguments)]
    fn audio_look(
        &self,
        p: &mut Painter,
        b: Rect,
        body: Rect,
        (cx, cw): (f32, f32),
        c: &Clip,
        colour: u32,
        chosen: bool,
    ) {
        if let Some((k, n)) = c.take_of().filter(|t| t.1 > 1) {
            let h = (body.h * 0.4 / n as f32).min(5.0);
            for t in 0..n {
                let ink = if t + 1 == k { TEXT } else { fade(colour, 0x60) };
                p.rect(body.x, body.y + body.h - (n - t) as f32 * h, body.w, (h - 1.0).max(1.0), 0.5, ink);
            }
        }
        let px = self.song_px;
        let (fi, fo) = (c.fades.0 as f32 * px, c.fades.1 as f32 * px);
        let curve = |t: f32| crate::create::curve(c.curve, t);
        // Each fade drawn from the floor up its curve.
        for (from, w, out) in [(cx, fi, false), (cx + cw - fo, fo, true)] {
            if w < 2.0 {
                continue;
            }
            let at = |k: f32| {
                let t = if out { 1.0 - k } else { k };
                (from + k * w, body.y + body.h - curve(t) * body.h)
            };
            for k in 0..12 {
                let (a, z) = (at(k as f32 / 12.0), at((k + 1) as f32 / 12.0));
                if a.0 >= body.x - 1.0 && z.0 <= body.x + body.w + 1.0 {
                    p.line(a, z, 1.5, TEXT);
                }
            }
        }
        if chosen {
            for hx in [cx + fi, cx + cw - fo] {
                if hx >= b.x - 1.0 && hx <= b.x + b.w + 1.0 {
                    p.rect(hx - 5.0, b.y + 2.0, 10.0, 10.0, 5.0, TEXT);
                }
            }
        }
    }

    /// What a clip is called and the colour it is drawn in.
    pub(super) fn clip_look<'a>(&'a self, s: &'a State, c: &'a Clip) -> (Cow<'a, str>, u32) {
        let name = match &c.kind {
            _ if !c.name.is_empty() => Cow::Borrowed(c.name.as_str()),
            Kind::Pattern(n) => Cow::Borrowed(self.project.patterns[*n].name.as_str()),
            Kind::Audio(path) => Cow::Owned(stem(path)),
            Kind::Automation { param, .. } => Cow::Owned(self.knob_name(*param)),
            Kind::Cue(d) => {
                let name = s.lights.sfx.engine.devices().get(*d).map_or("FX", |d| d.name.as_str());
                Cow::Owned(format!("Cue {name}"))
            }
        };
        let of = match &c.kind {
            Kind::Pattern(n) if c.colour == 0 => self.project.patterns[*n].colour,
            _ => c.colour,
        };
        let own = tint(of);
        (name, if own == 0 { kind_ink(&c.kind) } else { own })
    }
}

/// A step or note as a clip draws it: where it starts and how long it is in steps (0 for a step), the band it is in
/// from the top of the clip (`high`) and how much of the clip's height that takes, and which band of the pattern it
/// is, one for each key of each channel.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    at: f32,
    len: f32,
    high: f32,
    tall: f32,
    band: u8,
}

/// Where a note of `key` is drawn in a channel's row, and how tall, as parts of the row: the channel's notes go from
/// `low` to `top`, so a tune is seen to rise and fall; one key alone is a thick bar in the middle.
fn note_band(key: u8, low: u8, top: u8) -> (f32, f32) {
    let span = f32::from(top - low);
    if span == 0.0 {
        return (0.2, 0.6);
    }
    let tall = (0.9 / (span + 1.0)).clamp(0.12, 0.3);
    (0.05 + f32::from(top - key) / span * (0.9 - tall), tall)
}

/// A pattern as its clips draw it, made again only when the pattern changes.
#[derive(Debug)]
pub struct Look {
    of: Pattern,
    /// In order of where they start, and the longest of them.
    marks: Vec<Mark>,
    longest: f32,
    rows: usize,
    span: f32,
}

impl Look {
    fn new(pat: &Pattern) -> Self {
        let mut marks = Vec::new();
        let span = (pat.ticks() / STEP).max(1);
        let rows = (0..pat.steps.len()).filter(|&k| !pat.is_empty(k)).count();
        let lane = 1.0 / rows.max(1) as f32;
        let mut bands: Vec<(usize, Option<u8>)> = Vec::new();
        let mut band = |of| {
            let k = bands.iter().position(|b| *b == of).unwrap_or_else(|| {
                bands.push(of);
                bands.len() - 1
            });
            k.min(usize::from(u8::MAX)) as u8
        };
        for (row, (k, steps)) in pat.steps.iter().enumerate().filter(|(k, _)| !pat.is_empty(*k)).enumerate() {
            // A channel with a loop of its own comes round within the pattern.
            let round = pat.loop_of(k).max(1);
            let notes: Vec<&Note> = pat.notes[k].iter().filter(|n| n.at < round * STEP).collect();
            let keys = || notes.iter().map(|n| n.pitch);
            let (low, top) = (keys().min().unwrap_or(0), keys().max().unwrap_or(0));
            let edge = row as f32 * lane;
            for from in (0..span).step_by(round as usize) {
                let on = steps.iter().take(round as usize).enumerate().filter(|(_, v)| **v > 0);
                marks.extend(on.map(|(i, &vel)| {
                    let tall = 0.8 * (0.35 + 0.65 * f32::from(vel.min(127)) / 127.0);
                    let high = edge + lane * (0.9 - tall);
                    Mark { at: (from + i as u32) as f32, len: 0.0, high, tall: lane * tall, band: band((row, None)) }
                }));
                let steps = |t: u32| t as f32 / STEP as f32;
                marks.extend(notes.iter().map(|n| {
                    let (high, tall) = note_band(n.pitch, low, top);
                    Mark {
                        at: from as f32 + steps(n.at),
                        len: steps(n.len).max(0.01),
                        high: edge + lane * high,
                        tall: lane * tall,
                        band: band((row, Some(n.pitch))),
                    }
                }));
            }
        }
        marks.sort_by(|a, b| a.at.total_cmp(&b.at));
        let longest = marks.iter().fold(0.0f32, |m, x| m.max(x.len));
        Look { of: pat.clone(), marks, longest, rows, span: span as f32 }
    }

    /// The pattern repeated along clip `c` in `body`, the clip starting at `cx` with `px` points to a step: steps as
    /// ticks, the louder the taller, notes as bars at their pitch. Zoomed out, those that share a point are drawn once.
    fn draw(&self, p: &mut Painter, body: Rect, (cx, px): (f32, f32), c: &Clip, colour: u32) {
        if self.rows == 0 || body.h < 6.0 {
            return;
        }
        let right = body.x + body.w;
        let start = cx - c.offset_ticks() as f32 / STEP as f32 * px;
        let wide = self.span * px;
        // The last point drawn at in each band.
        let mut drawn = [f32::MIN; 256];
        let mut base = start + ((body.x - start) / wide).floor().max(0.0) * wide;
        while base < right {
            let from = (body.x - base) / px - self.longest.max(2.5 / px);
            for m in &self.marks[self.marks.partition_point(|m| m.at < from)..] {
                let x = base + m.at * px;
                if x >= right - 1.0 {
                    break;
                }
                let last = &mut drawn[usize::from(m.band)];
                let left = x.max(body.x);
                if left - *last < 1.5 {
                    continue;
                }
                let end = match m.len == 0.0 {
                    true => left + (px - 1.0).clamp(1.0, 4.0),
                    false => (x + (m.len * px - 1.0).max(1.0)).min(right),
                };
                if end <= left {
                    continue;
                }
                let tall = (m.tall * body.h).max(1.0);
                p.rect(left, body.y + (m.high * body.h).min(body.h - tall), end - left, tall, 0.5, colour);
                *last = left;
            }
            base += wide;
        }
    }
}

/// The colour a clip of this kind has when it is given none.
fn kind_ink(k: &Kind) -> u32 {
    match k {
        Kind::Pattern(_) => kit::NOTE,
        Kind::Audio(_) => MARK,
        Kind::Automation { .. } => kit::AUTO,
        Kind::Cue(_) => CUE,
    }
}

/// An automation line over the whole clip, drawn where `body` shows it: each stretch on its ease with the ground
/// under it tinted, its points, and, open (with the `point` last touched), the handles that bend it.
fn line_look(p: &mut Painter, (whole, body): (Rect, Rect), points: &[Point], ink: u32, point: Option<usize>) {
    let y = |level: f32| whole.y + (1.0 - level) * whole.h;
    let x = |at: f32| whole.x + at * whole.w;
    let right = body.x + body.w;
    let mut part = |a: (f32, f32), b: (f32, f32)| {
        // Cut to what is on the screen, on the line itself.
        let on = |f: f32| if b.0 > a.0 { a.1 + (b.1 - a.1) * (f - a.0) / (b.0 - a.0) } else { b.1 };
        let (x0, x1) = (a.0.max(body.x), b.0.min(right));
        if x1 < x0 {
            return;
        }
        let (a, b) = if b.0 > a.0 { ((x0, on(x0)), (x1, on(x1))) } else { (a, b) };
        p.line(a, b, 2.0, ink);
    };
    let ends = (points.first(), points.last());
    if let (Some(a), Some(z)) = ends {
        part((x(0.0), y(a.level)), (x(a.at), y(a.level)));
        part((x(z.at), y(z.level)), (x(1.0), y(z.level)));
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (xa, xb) = (x(a.at), x(b.at));
        if xb < body.x || xa > right {
            continue;
        }
        let at = |t: f32| (xa + (xb - xa) * t, y(a.level + (b.level - a.level) * a.ease.at(t)));
        match a.ease {
            Ease::Hold => {
                part(at(0.0), (xb, y(a.level)));
                part((xb, y(a.level)), at(1.0));
            }
            Ease::Curve(t) if t.abs() < 0.01 => part(at(0.0), at(1.0)),
            _ => {
                let n = ((xb - xa) / 3.0).clamp(6.0, 160.0) as usize;
                for k in 0..n {
                    part(at(k as f32 / n as f32), at((k + 1) as f32 / n as f32));
                }
            }
        }
    }
    let seen = |x: f32| x >= body.x - 1.0 && x <= right + 1.0;
    let size = if point.is_some() { 4.0 } else { 2.0 };
    for (k, q) in points.iter().enumerate() {
        if seen(x(q.at)) && (point.is_some() || points.len() < 64) {
            let r = if point == Some(k) { 5.5 } else { size };
            let ink = if point == Some(k) { SUGAR } else { TEXT };
            p.rect(x(q.at) - r, y(q.level) - r, 2.0 * r, 2.0 * r, r, ink);
        }
        if point.is_some()
            && let Some((at, level)) = bend_at(points, k).filter(|q| seen(x(q.0)))
        {
            p.outlined(x(at) - 3.5, y(level) - 3.5, 7.0, 7.0, 3.5, kit::INK1, 1.0, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_names_get_more_room_as_the_song_gets_wider() {
        let names = |w: f32, h: f32| {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.section = SONG;
            super::super::tests::paint_at(&mut s, w, h);
            let whole = s.create.bars.areas[2];
            s.create.lanes.r.x - whole.x
        };
        for ((w, h), want) in [((900.0, 412.0), 92.0), ((1400.0, 412.0), 112.0), ((1400.0, 900.0), 136.0)] {
            assert!((names(w, h) - want).abs() < 0.01, "{w} by {h}: {} for {want}", names(w, h));
        }
    }

    #[test]
    fn a_pattern_is_drawn_from_its_marks_in_order_and_each_channel_by_its_row() {
        let mut p = crate::create::Project::default();
        p.patterns[0].notes[4] = vec![Note::new(6 * STEP, 48, 40, 90), Note::new(0, STEP, 36, 90)];
        let l = Look::new(&p.patterns[0]);
        assert_eq!((l.rows, l.span, l.longest), (4, 16.0, 2.0), "the kick, snare, hat and bass");
        assert!(l.marks.windows(2).all(|w| w[0].at <= w[1].at));
        assert_eq!(l.marks.iter().filter(|m| m.high < 0.25).count(), 4, "the kick's four");
        let bass: Vec<&Mark> = l.marks.iter().filter(|m| m.len > 0.0 && m.high >= 0.75).collect();
        assert_eq!(bass.len(), 2);
        assert!(bass[0].high > bass[1].high, "the lower key is drawn lower");
        assert!(bass.iter().all(|m| m.high + m.tall <= 1.0), "within its row");
    }

    #[test]
    fn a_chord_is_drawn_key_by_key_and_one_key_alone_is_a_thick_bar() {
        assert_eq!(note_band(60, 60, 60), (0.2, 0.6));
        let chord = [67, 64, 60].map(|k| note_band(k, 60, 67));
        assert!(chord.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0), "keys do not touch: {chord:?}");
        let far = [note_band(0, 0, 127), note_band(127, 0, 127)];
        assert!(far.iter().all(|(high, tall)| *high >= 0.05 && high + tall <= 0.951 && *tall >= 0.12));
    }
}
