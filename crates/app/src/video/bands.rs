//! Black bands baked into a video's picture (a wide film in a 16:9 frame, a 4:3 clip with black at its sides),
//! found on a sparse grid of a few frames' brightness and left out of what is handed to the screen.

use std::sync::Mutex;
use std::time::Instant;

use super::planes::Layout;

/// Above the black level (16 in limited range, 0 in full) by at most this, a sample counts as black.
const DARK: u8 = 20;
/// The most a black line's samples may differ among themselves: a band is flat, a dark scene seldom is.
const FLAT: u8 = 12;
/// The middle of a frame this far above black on average is plainly lit; only such frames are evidence.
const LIT: u32 = 40;
/// Lit frames looked at before deciding, one frame in every `EVERY`: half a second of video. The decision is
/// shown only from the next scene that has the bands too, and the mask (mask.rs) follows them meanwhile, so it
/// need not wait longer.
const EVIDENCE: u32 = 5;
const EVERY: u32 = 3;
/// Once bands are cut, one frame in so many is looked at again for picture where a band was thought to be.
const RECHECK: u32 = 90;
/// Samples along each line looked at, as many as the GPU reads of a picture drawn in place.
const ACROSS: usize = sugar_ui::look::ACROSS;
/// The largest share of a frame's height or width that may be cut from any one side.
const MOST: f32 = 0.4;
/// Half-dark lines at a band's inner edge, cut with it so no dark hairline is left.
const SOFT: u32 = 2;
/// A jump of the middle's brightness by this much from one frame to the next is taken for a cut of scene.
pub(super) const SCENE: u32 = 24;
/// Frames a decision waits for a cut of scene or a seek before the frame then passing is asked instead.
const WAIT: u32 = 240;
/// Times a decision may be undone by the scene after it before the video is shown whole for good.
const RETRIES: u32 = 2;
/// Frames looked at without a lit one before it is said, once, that nothing is decided yet.
const UNLIT: u32 = 50;
/// Videos whose bands are kept, across launches too.
const KEEP: usize = 512;
/// Share of a line's samples, at the least, that must be black and flat for it to count as a bar's: the rest
/// may be a logo, a channel's bug or a watermark over part of it, halo and all.
const DENSE: f32 = 0.9;
/// Samples of a line that may be lit or off the bar's flat black and it still counts as a bar's.
const SPECKS: usize = ACROSS - (ACROSS as f32 * DENSE + 0.999) as usize;
/// Lines of picture into a band, at least, that are its edge's noise and the codec's, not picture.
const TOL: u32 = 4;
/// Looks in a row with picture a little into a band before it is shown again; a big intrusion is at once.
const INTRUDED: u32 = 3;

/// The most of a frame's height a bar may take, and of its width (a tall clip's): more is a dark scene's.
pub(super) const BAR_MOST: f32 = 0.25;
pub(super) const SIDE_MOST: f32 = 0.4;
/// A bar at the top or foot alone, a ticker's, may take at most this share of the height.
pub(super) const ALONE: f32 = 0.08;
/// Share of the middle's samples black past which a frame is too dark to say anything of its bars.
const UNSEEN: f32 = 0.65;

/// Whether a frame is too dark to be evidence of bars, there or gone: its middle dim on average or mostly black.
pub(super) fn dim(p: &impl Luma, black: u8) -> bool {
    let blackish = black.saturating_add(DARK);
    let (mut sum, mut dark) = (0u32, 0usize);
    for j in 0..8 {
        for i in 0..ACROSS {
            let v = p.middle(i, j);
            sum += u32::from(v);
            dark += usize::from(v <= blackish);
        }
    }
    let n = 8 * ACROSS;
    sum / (n as u32) < u32::from(black) + LIT || dark as f32 > n as f32 * UNSEEN
}

/// Whether line `n` is pure black, every sample within the codec's noise of `black`: as a bar's are.
pub(super) fn pure(p: &impl Luma, n: usize, across: bool, black: u8) -> bool {
    (0..ACROSS).all(|i| p.along(n, across, i) <= black.saturating_add(NOISE))
}

/// Above black by at most this, a sample is black past doubt.
const NOISE: u8 = 6;

/// Bars at the top and foot of `h` lines as a letterbox: two are one, the lesser; one alone is kept only as
/// small as a ticker; none takes more than `BAR_MOST`. None when they are no letterbox.
pub(super) fn rows(top: u32, foot: u32, h: u32) -> Option<(u32, u32)> {
    let (most, alone) = ((h as f32 * BAR_MOST) as u32, (h as f32 * ALONE) as u32);
    match (top, foot) {
        (t, f) if t > most || f > most => None,
        (0, 0) => Some((0, 0)),
        (t, 0) => (t <= alone).then_some((t, 0)),
        (0, f) => (f <= alone).then_some((0, f)),
        (t, f) => Some((t.min(f), t.min(f))),
    }
}

/// Lines of picture into a band of `cut` lines that still count as its edge.
pub(super) fn tolerance(cut: u32) -> u32 {
    TOL.max(cut / 25)
}

/// Bars at the two sides `a` and `b` as one pair: within a few lines of each other, both the lesser.
pub(super) fn paired(a: u32, b: u32) -> Option<u32> {
    (a > 0 && b > 0 && a.abs_diff(b) <= tolerance(a.max(b))).then_some(a.min(b))
}

/// Lines cut at the top and foot and columns at the left and right of a frame so large.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bands {
    pub top: u32,
    pub foot: u32,
    pub left: u32,
    pub right: u32,
    pub width: u32,
    pub height: u32,
}

impl Bands {
    fn none(&self) -> bool {
        self.top + self.foot + self.left + self.right == 0
    }

    /// The same bands in a frame of another size, as when the stream's quality changes.
    pub fn at(&self, width: u32, height: u32) -> Self {
        let s = |v: u32, from: u32, to: u32| (u64::from(v) * u64::from(to) / u64::from(from.max(1))) as u32;
        Self {
            top: s(self.top, self.height, height),
            foot: s(self.foot, self.height, height),
            left: s(self.left, self.width, width),
            right: s(self.right, self.width, width),
            width,
            height,
        }
    }

    /// The frame's layout less its bands, on even lines and columns as the half-size colour planes need.
    pub fn cut(&self, l: Layout) -> Layout {
        match self.inside(l.width, l.height) {
            Some([left, top, w, h]) => l.cut(left, top, w, h),
            None => l,
        }
    }

    /// The picture left of a frame `width` by `height` as its corner and size, on even lines and columns; none
    /// when nothing is cut.
    pub fn inside(&self, width: u32, height: u32) -> Option<[u32; 4]> {
        if self.none() {
            return None;
        }
        let b = self.at(width, height);
        let (top, left) = (b.top.next_multiple_of(2), b.left.next_multiple_of(2));
        let h = height.saturating_sub(top + b.foot) & !1;
        let w = width.saturating_sub(left + b.right) & !1;
        (h >= 2 && w >= 2).then_some([left, top, w, h])
    }

    fn told(&self) -> String {
        let (w, h) = (self.width - self.left - self.right, self.height - self.top - self.foot);
        format!(
            "{} lines at the top and {} at the foot of {}, {} columns at the left and {} at the right of {}, \
             the picture is {w}x{h}",
            self.top, self.foot, self.height, self.left, self.right, self.width
        )
    }
}

static KEPT: Mutex<Option<Vec<(String, Bands)>>> = Mutex::new(None);

/// The file the bands found are kept in across launches, a video's key and its bands to a line.
fn kept_file() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("bands.tsv"))
}

/// Reads kept bands, one `key top foot left right width height` to a line, tab-separated.
fn read_kept(text: &str) -> Vec<(String, Bands)> {
    let line = |l: &str| {
        let (key, rest) = l.split_once('\t')?;
        let v: Vec<u32> = rest.split('\t').map(str::parse).collect::<Result<_, _>>().ok()?;
        let &[top, foot, left, right, width, height] = v.as_slice() else { return None };
        (!key.is_empty()).then(|| (key.to_owned(), Bands { top, foot, left, right, width, height }))
    };
    text.lines().filter_map(line).collect()
}

fn write_kept(k: &[(String, Bands)]) -> String {
    k.iter()
        .map(|(id, b)| format!("{id}\t{}\t{}\t{}\t{}\t{}\t{}\n", b.top, b.foot, b.left, b.right, b.width, b.height))
        .collect()
}

fn kept() -> std::sync::MutexGuard<'static, Option<Vec<(String, Bands)>>> {
    let mut k = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if k.is_none() {
        let text = if cfg!(test) { None } else { kept_file().and_then(|f| std::fs::read_to_string(f).ok()) };
        *k = Some(text.as_deref().map(read_kept).unwrap_or_default());
    }
    k
}

/// The bands kept for `key`, found this launch or an earlier one.
fn kept_for(key: &str) -> Option<Bands> {
    kept().iter().flatten().find(|(id, _)| !key.is_empty() && id == key).map(|(_, b)| *b)
}

fn keep(key: &str, b: Option<Bands>) {
    if key.is_empty() {
        return;
    }
    let mut guard = kept();
    let k = guard.get_or_insert_default();
    let was = k.iter().find(|(id, _)| id == key).map(|(_, b)| *b);
    if was == b {
        return;
    }
    k.retain(|(id, _)| id != key);
    if let Some(b) = b {
        if k.len() >= KEEP {
            k.remove(0);
        }
        k.push((key.to_owned(), b));
    }
    if !cfg!(test)
        && let Some(f) = kept_file()
    {
        let _ = std::fs::write(f, write_kept(k));
    }
}

/// One side of a frame as looked at: black lines from its edge, those cut with the half-dark ones after them,
/// and whether the picture plainly begins there (not a caption, a moon or more darkness).
#[derive(Clone, Copy, Debug)]
pub(super) struct Side {
    pub(super) run: u32,
    pub(super) cut: u32,
    pub(super) clean: bool,
}

/// What the lit frames looked at have shown of one side.
#[derive(Clone, Debug, Default)]
struct Seen {
    runs: Vec<u32>,
    cuts: Vec<u32>,
}

impl Seen {
    fn add(&mut self, s: Side) {
        self.runs.push(s.run);
        if s.clean {
            self.cuts.push(s.cut);
        }
    }

    /// The band most frames had, once the picture plainly began past it on most of them; a frame or so with
    /// picture inside it (a flash, the codec's noise at its edge) is outvoted, more are not.
    fn cut(&self) -> u32 {
        let n = self.runs.len();
        if self.cuts.len() * 2 < n.max(1) {
            return 0;
        }
        let mut cuts = self.cuts.clone();
        cuts.sort_unstable();
        let c = cuts[(cuts.len() - 1) / 2];
        let into = self.runs.iter().filter(|&&r| r + SOFT + tolerance(c) < c).count();
        let deep = self.runs.iter().any(|&r| (r + SOFT) * 2 < c);
        if deep || into * 4 > n { 0 } else { c }
    }

    /// How far it was dark on most frames, a band or not.
    fn dark(&self) -> u32 {
        let mut runs = self.runs.clone();
        runs.sort_unstable();
        runs.get(runs.len().saturating_sub(1) / 2).copied().unwrap_or(0)
    }

    /// Every frame had the same band, plainly.
    fn sure(&self, c: u32) -> bool {
        c > 0 && self.cuts.len() == self.runs.len() && self.cuts.iter().all(|&k| k.abs_diff(c) <= tolerance(c))
    }
}

/// A sample of the brightness plane as 8 bits, or black past its bytes: of a 16-bit word its high byte when the
/// 10 bits are held high (P010), else the word's 10 bits less their lowest two.
fn px(raw: &[u8], l: &Layout, x: usize, y: usize) -> u8 {
    let at = l.luma.at + y * l.luma.row + x * l.luma.step;
    match (l.sample, l.low) {
        (2, false) => raw.get(at + 1).copied().unwrap_or(0),
        (2, true) => raw.get(at..at + 2).map_or(0, |w| (u16::from_le_bytes([w[0], w[1]]) >> 2).min(255) as u8),
        _ => raw.get(at).copied().unwrap_or(0),
    }
}

/// A picture's brightness where bands are looked for: `ACROSS` samples along each of its lines, and the middle's
/// grid; read from its planes, or by the GPU from a picture drawn in place (look.rs in the ui).
pub(super) trait Luma {
    fn size(&self) -> (u32, u32);
    /// Sample `i` along row `n` when `across`, else along column `n`.
    fn along(&self, n: usize, across: bool, i: usize) -> u8;
    /// Sample `i` of row `j` of the middle's grid.
    fn middle(&self, i: usize, j: usize) -> u8;
}

/// A frame's planes, `raw` as laid out by `Layout`.
pub(super) struct Planes<'a>(pub &'a [u8], pub &'a Layout);

impl Luma for Planes<'_> {
    fn size(&self) -> (u32, u32) {
        (self.1.width, self.1.height)
    }

    fn along(&self, n: usize, across: bool, i: usize) -> u8 {
        let (raw, l) = (self.0, self.1);
        let len = if across { l.width } else { l.height } as usize;
        let at = (2 * i + 1) * len / (2 * ACROSS);
        if across { px(raw, l, at, n) } else { px(raw, l, n, at) }
    }

    fn middle(&self, i: usize, j: usize) -> u8 {
        let (w, h) = (self.1.width as usize, self.1.height as usize);
        px(self.0, self.1, w / 4 + (2 * i + 1) * w / (4 * ACROSS), h / 4 + (2 * j + 1) * h / 32)
    }
}

/// The lines the GPU read of a picture drawn in place: in its whole rectangle (0), or the part shown (1). A line
/// not read is taken as black before the first line read from its edge, as the bar it is in, else as picture.
#[cfg(any(target_os = "android", test))]
pub(super) struct Probed<'a>(pub &'a sugar_ui::look::Looked, pub usize, pub u8);

#[cfg(any(target_os = "android", test))]
impl Luma for Probed<'_> {
    fn size(&self) -> (u32, u32) {
        self.0.part(self.1).map_or((0, 0), |p| (p.rect[2], p.rect[3]))
    }

    fn along(&self, n: usize, across: bool, i: usize) -> u8 {
        if let Some(v) = self.0.along(self.1, n, across, i) {
            return v;
        }
        let Some(p) = self.0.part(self.1) else { return 0 };
        let (len, first) = if across { (p.rect[3], 0) } else { (p.rect[2], 2) };
        let e = (len as usize).saturating_sub(n + 1);
        let barred = n < p.spans[first][0] as usize || e < p.spans[first + 1][0] as usize;
        if barred { self.2 } else { UNREAD }
    }

    fn middle(&self, i: usize, j: usize) -> u8 {
        self.0.middle(self.1, i, j)
    }
}

/// What a line not read beyond a bar's edge is taken as: plainly picture, so the bar is found to end there.
#[cfg(any(target_os = "android", test))]
const UNREAD: u8 = 200;

/// Whether a line is a bar's: at least `DENSE` of its samples black and, among themselves, flat. The rest are
/// left out whatever they are, so a logo's bright core and the dim halo round it (or a half-clear watermark)
/// break no bar; a dark scene's line seldom has so many samples so alike.
fn barred(p: &impl Luma, n: usize, across: bool, black: u8) -> bool {
    let mut v = [0u8; ACROSS];
    for (i, s) in v.iter_mut().enumerate() {
        *s = p.along(n, across, i);
    }
    flat_black(&mut v, black)
}

/// Whether the darkest `ACROSS - SPECKS` of a line's samples are all black and within `FLAT` of each other.
fn flat_black(v: &mut [u8; ACROSS], black: u8) -> bool {
    v.sort_unstable();
    let core = &v[..ACROSS - SPECKS];
    let (lo, hi) = (core[0], core[core.len() - 1]);
    hi <= black.saturating_add(DARK) && hi - lo <= FLAT
}

/// Brightest and darkest of a line's samples, their mean, and how many are above black.
fn line(p: &impl Luma, n: usize, across: bool, black: u8) -> (u8, u8, u32, usize) {
    let (mut hi, mut lo, mut sum, mut lit) = (0u8, u8::MAX, 0u32, 0usize);
    for i in 0..ACROSS {
        let v = p.along(n, across, i);
        (hi, lo, sum) = (hi.max(v), lo.min(v), sum + u32::from(v));
        lit += usize::from(v > black.saturating_add(DARK));
    }
    (hi, lo, sum / ACROSS as u32, lit)
}

/// The middle half's mean brightness, from a grid of 8 by `ACROSS` samples.
pub(super) fn middle(p: &impl Luma) -> u32 {
    let mut sum = 0u32;
    for j in 0..8 {
        for i in 0..ACROSS {
            sum += u32::from(p.middle(i, j));
        }
    }
    sum / (8 * ACROSS as u32)
}

/// Looks in from one edge: `from_end` for the foot or the right, `across` for lines that run across (top, foot).
pub(super) fn side(p: &impl Luma, across: bool, from_end: bool, black: u8) -> Side {
    let (w, h) = p.size();
    let len = if across { h } else { w };
    let most = (len as f32 * MOST) as u32;
    let at = |k: u32| (if from_end { len - 1 - k } else { k }) as usize;
    let mut run = 0;
    while run < most && barred(p, at(run), across, black) {
        run += 1;
    }
    if run == 0 || run >= most {
        return Side { run, cut: 0, clean: false };
    }
    let mut cut = run;
    while cut < run + SOFT && line(p, at(cut), across, black).2 < u32::from(black) + 2 * u32::from(DARK) {
        cut += 1;
    }
    let clean = line(p, at(cut), across, black).3 >= ACROSS / 4;
    Side { run, cut, clean }
}

/// Finds a video's black bands on the frames of one layer as they pass and says how to cut each.
pub struct Trim {
    name: String,
    key: String,
    frames: u32,
    begun: Option<Instant>,
    looked: u32,
    unlit: u32,
    size: (u32, u32),
    seen: [Seen; 4],
    decided: bool,
    pending: Option<Bands>,
    waited: u32,
    retried: u32,
    mid: Option<u32>,
    shown: Bands,
    /// Frames between two looks for picture in a band cut: every one when the looking costs nothing.
    recheck: u32,
    /// Frames between two looks while undecided: every one when the looking costs nothing.
    every: u32,
    /// Looks in a row with picture a little into each band cut.
    into: [u32; 4],
}

impl Trim {
    /// For the video `name` in the logs, kept under `key` (none when empty): starts cut when kept earlier.
    pub fn new(name: &str, key: &str) -> Self {
        let mut t = Self {
            name: name.to_owned(),
            key: key.to_owned(),
            frames: 0,
            begun: None,
            looked: 0,
            unlit: 0,
            size: (0, 0),
            seen: Default::default(),
            decided: false,
            pending: None,
            waited: 0,
            retried: 0,
            mid: None,
            shown: Bands::default(),
            recheck: RECHECK,
            every: EVERY,
            into: [0; 4],
        };
        // None found before is looked for again: a small stream's noise may have hidden them.
        if let Some(b) = kept_for(key).filter(|b| !b.none()) {
            crate::log::note(&format!("video {name}: black bands as found before, still looked at: {}", b.told()));
            (t.decided, t.shown) = (true, b);
        }
        t
    }

    /// The bands decided, shown or waiting to be.
    #[cfg(test)]
    fn decision(&self) -> Option<Bands> {
        self.decided.then(|| self.pending.unwrap_or(self.shown))
    }

    /// Looks for picture in a band cut at every frame: when the GPU reads the lines, nothing is spent on it.
    #[cfg(any(target_os = "android", test))]
    pub fn watch(&mut self) {
        (self.recheck, self.every) = (1, 1);
    }

    /// Whether the bands are decided and shown, so frames need not be looked at for them but now and then.
    #[cfg(any(target_os = "android", test))]
    pub fn settled(&self) -> bool {
        self.decided && self.pending.is_none()
    }

    /// The bands left out now.
    #[cfg(any(target_os = "android", test))]
    pub fn shown(&self) -> Bands {
        self.shown
    }

    /// A seek is a jump of the picture anyway: a decision waiting for a cut of scene is shown with it.
    pub fn sought(&mut self) {
        if let Some(b) = self.pending.take() {
            self.shown = b;
        }
    }

    /// The layout of a frame whose bytes are `raw`, less its bands; `full` when black is 0, not 16.
    pub fn laid(&mut self, l: Layout, raw: &[u8], full: bool) -> Layout {
        self.bands(&Planes(raw, &l), full).cut(l)
    }

    /// The bands to leave out of the frame `p` is of, cut or not, in its size; `full` when black is 0, not 16.
    pub(super) fn bands(&mut self, p: &impl Luma, full: bool) -> Bands {
        let black = if full { 0 } else { 16 };
        let n = self.frames;
        self.frames += 1;
        self.begun.get_or_insert_with(Instant::now);
        if let Some(b) = self.pending {
            let mid = middle(p);
            let jump = self.mid.is_some_and(|m| m.abs_diff(mid) >= SCENE);
            self.mid = Some(mid);
            self.waited += 1;
            if (jump || self.waited >= WAIT) && mid >= u32::from(black) + LIT {
                self.confirm(b, p, black);
            }
        } else if !self.decided && n.is_multiple_of(self.every) {
            self.adopt(p);
            if !self.decided {
                self.look(p, black);
            }
        } else if self.decided && !self.shown.none() && n.is_multiple_of(self.recheck) {
            self.recheck(p, black);
        }
        self.shown
    }

    fn sides(p: &impl Luma, black: u8) -> [Side; 4] {
        [(true, false), (true, true), (false, false), (false, true)].map(|(across, end)| side(p, across, end, black))
    }

    /// Bands another stream of the same video found meanwhile (a sharper one fading in, or the one beneath it),
    /// in this one's size: taken as they are, and still looked at.
    fn adopt(&mut self, p: &impl Luma) {
        let Some(b) = kept_for(&self.key).filter(|b| !b.none()) else { return };
        let (w, h) = p.size();
        (self.decided, self.shown) = (true, b.at(w, h));
        crate::log::note(&format!(
            "video {}: black bands as another stream of it found: {}",
            self.name,
            self.shown.told()
        ));
    }

    fn look(&mut self, p: &impl Luma, black: u8) {
        let (w, h) = p.size();
        if self.size != (w, h) {
            (self.size, self.seen, self.looked) = ((w, h), Default::default(), 0);
        }
        if dim(p, black) {
            self.unlit += 1;
            if self.unlit == UNLIT && self.looked == 0 {
                let f = self.frames;
                crate::log::note(&format!("video {}: black bands not judged yet, {f} frames too dark", self.name));
            }
            return;
        }
        for (s, now) in self.seen.iter_mut().zip(Self::sides(p, black)) {
            s.add(now);
        }
        self.looked += 1;
        if self.looked < EVIDENCE {
            return;
        }
        let [top, foot, mut left, mut right] = std::array::from_fn(|i| self.seen[i].cut());
        // A top or foot band alone is kept when the other side was as dark (a caption over it), else as rows says.
        let (dt, df) = (self.seen[0].dark(), self.seen[1].dark());
        let twin = |c: u32, d: u32| d + SOFT + tolerance(c) >= c && c as f32 <= h as f32 * BAR_MOST;
        let (top, foot) = match (top, foot) {
            (t, 0) if twin(t, df) => (t, 0),
            (0, f) if twin(f, dt) => (0, f),
            (t, f) => rows(t, f, h).unwrap_or((0, 0)),
        };
        // Bars at the sides go in pairs: two near alike are one size, one alone is the other's twin when that
        // side was as dark (a logo over it), else no bar, lest the picture be pushed off its middle.
        let (dl, dr) = (self.seen[2].dark(), self.seen[3].dark());
        (left, right) = match (left, right) {
            (0, 0) => (0, 0),
            (l, r) if paired(l, r).is_some() => (l.min(r), l.min(r)),
            (l, 0) if dr + SOFT + tolerance(l) >= l => (l, l),
            (0, r) if dl + SOFT + tolerance(r) >= r => (r, r),
            _ => (0, 0),
        };
        let b = Bands { top, foot, left, right, width: w, height: h };
        // Plain bars at both sides on every frame, read by the GPU at each, need no next scene to be believed.
        let sure = self.every == 1
            && top + foot == 0
            && paired(self.seen[2].cut(), self.seen[3].cut()).is_some()
            && self.seen[2].sure(left)
            && self.seen[3].sure(right);
        self.decided = true;
        keep(&self.key, Some(b));
        let ms = self.begun.map_or(0, |t| t.elapsed().as_millis());
        let (name, f) = (&self.name, self.frames);
        if b.none() {
            self.shown = b;
            crate::log::note(&format!("video {name}: no black bands, decided after {f} frames in {ms} ms"));
            return;
        }
        if sure {
            self.shown = b;
            crate::log::note(&format!(
                "video {name}: black bands left out at once, plain on every frame, {}, decided after {f} frames \
                 in {ms} ms",
                b.told()
            ));
            return;
        }
        crate::log::note(&format!(
            "video {name}: black bands left out, {}, decided after {f} frames in {ms} ms, shown from the next \
             scene if it has them too",
            b.told()
        ));
        (self.pending, self.waited, self.mid) = (Some(b), 0, None);
    }

    /// The scene after the one the bands were found in: black there too, they are left out from this frame on.
    /// Picture there, they were that scene's own dark, and the looking starts over, `RETRIES` times at most.
    fn confirm(&mut self, b: Bands, p: &impl Luma, black: u8) {
        self.pending = None;
        let (w, h) = p.size();
        let at = b.at(w, h);
        let cuts = [at.top, at.foot, at.left, at.right];
        if Self::sides(p, black).iter().zip(cuts).all(|(s, cut)| cut == 0 || s.run + SOFT + 1 >= cut) {
            self.shown = b;
            crate::log::note(&format!("video {}: black bands in the next scene too, left out from here", self.name));
            return;
        }
        self.retried += 1;
        let over = self.retried >= RETRIES;
        (self.decided, self.seen, self.looked) = (over, Default::default(), 0);
        keep(&self.key, over.then(|| Bands { width: w, height: h, ..Bands::default() }));
        let then = if over { "the video is shown whole" } else { "looking again" };
        crate::log::note(&format!(
            "video {}: the next scene has picture where black bands were found, they were that scene's dark; {then}",
            self.name
        ));
    }

    /// Decided the video has no bands: the mask needs stronger proof of any.
    pub fn whole(&self) -> bool {
        self.decided && self.pending.is_none() && self.shown.none()
    }

    /// Picture where a band was thought to be: that side is shown whole again at once, and nothing kept.
    fn recheck(&mut self, p: &impl Luma, black: u8) {
        let (w, h) = p.size();
        let b = self.shown.at(w, h);
        let now = Self::sides(p, black);
        let was = [b.top, b.foot, b.left, b.right];
        let mut wider = self.shown;
        let mut why = Vec::new();
        for (i, (s, cut)) in now.iter().zip(was).enumerate() {
            // A few lines in are the edge's noise; a little more must be seen a few times; much more at once.
            let into = if cut > 0 { cut.saturating_sub(s.run + SOFT) } else { 0 };
            self.into[i] = if into > tolerance(cut) { self.into[i] + 1 } else { 0 };
            if into > tolerance(cut) && (self.into[i] >= INTRUDED || into * 2 > cut) {
                self.into[i] = 0;
                let (lines, at) =
                    if i < 2 { ("lines", ["top", "foot"][i]) } else { ("columns", ["left", "right"][i - 2]) };
                why.push(format!("picture {} {lines} into the {cut} at the {at}", cut - s.run));
                match i {
                    0 => wider.top = 0,
                    1 => wider.foot = 0,
                    2 => wider.left = 0,
                    _ => wider.right = 0,
                }
            }
        }
        if why.is_empty() {
            return;
        }
        // Bands at the sides go together: one left alone would push the picture off its middle.
        if (wider.left == 0) != (wider.right == 0) {
            (wider.left, wider.right) = (0, 0);
        }
        self.shown = wider;
        keep(&self.key, None);
        crate::log::note(&format!("video {}: black bands shown again, {}", self.name, why.join(" and ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 640;
    const H: u32 = 360;

    /// A frame of `w` by `h` whose brightness at each place is `at(x, y)`, its colour grey.
    fn frame(w: u32, h: u32, at: impl Fn(u32, u32) -> u8) -> (Layout, Vec<u8>) {
        let mut raw: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect();
        raw.resize((w * h * 3 / 2) as usize, 128);
        (Layout::guessed(w, h, w as usize, h as usize, true), raw)
    }

    /// Lit picture that changes from frame to frame, with a cut of scene every 20.
    fn picture(t: u32, x: u32, y: u32) -> u8 {
        let base = if (t / 20) % 2 == 0 { 70 } else { 110 };
        (base + (x * 7 + y * 3 + t * 13) % 120) as u8
    }

    /// A little noise, the same for the same place and frame.
    fn noise(t: u32, x: u32, y: u32) -> u8 {
        ((x * 31 + y * 17 + t * 7) % 5) as u8
    }

    fn run(t: &mut Trim, frames: u32, at: impl Fn(u32, u32, u32) -> u8) -> Layout {
        let mut last = None;
        for n in 0..frames {
            let (l, raw) = frame(W, H, |x, y| at(n, x, y));
            last = Some(t.laid(l, &raw, false));
        }
        last.unwrap()
    }

    fn trim() -> Trim {
        Trim::new("test", "")
    }

    fn letterbox(bands: u32, edge: Option<u8>) -> impl Fn(u32, u32, u32) -> u8 {
        move |t, x, y| match y {
            y if y < bands || y >= H - bands => 16 + noise(t, x, y),
            y if y == bands || y == H - bands - 1 => edge.unwrap_or_else(|| picture(t, x, y)),
            y => picture(t, x, y),
        }
    }

    fn near(got: u32, want: u32) -> bool {
        got.abs_diff(want) <= 2
    }

    #[test]
    fn bands_of_ten_bit_frames_are_cut_as_those_of_eight_bit_ones() {
        for joined in [true, false] {
            let mut t = trim();
            let bands = letterbox(46, None);
            let mut last = None;
            for n in 0..80 {
                let mut raw = Vec::with_capacity((W * H * 3) as usize);
                for (x, y) in (0..H).flat_map(|y| (0..W).map(move |x| (x, y))) {
                    let v = u16::from(bands(n, x, y)) << 2;
                    raw.extend_from_slice(&(if joined { v << 6 } else { v }).to_le_bytes());
                }
                raw.resize((W * H * 3) as usize, 0x80);
                let l = Layout::guessed_in(W, H, 2 * W as usize, H as usize, joined, 2);
                last = Some(t.laid(l, &raw, false));
            }
            let l = last.unwrap();
            assert!(near((l.luma.at / l.luma.row) as u32, 46), "joined {joined}: {l:?}");
            assert!(near(l.height, 268), "joined {joined}: {l:?}");
        }
    }

    #[test]
    fn bands_at_the_top_and_foot_are_cut_to_the_picture() {
        for edge in [None, Some(50)] {
            let mut t = trim();
            let l = run(&mut t, 80, letterbox(46, edge));
            let b = t.decision().expect("decided");
            let top = (l.luma.at / l.luma.row) as u32;
            assert!(near(top, 46) || (edge.is_some() && near(top, 47)), "{b:?} {l:?}");
            assert!(near(l.height, if edge.is_some() { 266 } else { 268 }), "{b:?} {l:?}");
            assert_eq!((b.left, b.right, l.width), (0, 0, W));
            assert_eq!(top % 2, 0);
        }
    }

    #[test]
    fn pure_black_bands_are_cut_too() {
        let mut t = trim();
        let l = run(&mut t, 80, |t, x, y| if !(46..H - 46).contains(&y) { 0 } else { picture(t, x, y) });
        assert!(near(l.height, 268) && near((l.luma.at / l.luma.row) as u32, 46), "{l:?}");
    }

    #[test]
    fn bands_at_the_sides_are_cut() {
        let mut t = trim();
        let l =
            run(&mut t, 80, |t, x, y| if !(80..W - 80).contains(&x) { 16 + noise(t, x, y) } else { picture(t, x, y) });
        assert!(near(l.width, 480) && near(l.luma.at as u32, 80) && l.height == H, "{l:?}");
    }

    #[test]
    fn a_tall_clip_in_a_wide_frame_shows_its_middle() {
        let mut t = trim();
        let l = run(&mut t, 80, |t, x, y| if !(218..W - 218).contains(&x) { 16 } else { picture(t, x, y) });
        assert!(near(l.width, 204), "{l:?}");
    }

    #[test]
    fn a_wholly_dark_video_is_not_cut_nor_decided() {
        let mut t = trim();
        let l = run(&mut t, 200, |t, x, y| 16 + noise(t, x, y));
        assert_eq!((l.width, l.height, t.decision()), (W, H, None));
    }

    #[test]
    fn a_fade_from_black_is_not_cut() {
        let mut t = trim();
        let l = run(&mut t, 90, |t, x, y| (16 + u32::from(picture(t, x, y)).saturating_sub(16) * t.min(30) / 30) as u8);
        assert_eq!((l.width, l.height), (W, H));
        assert_eq!(t.decision().map(|b| b.none()), Some(true));
    }

    #[test]
    fn a_night_with_a_bright_moon_near_the_top_is_not_cut() {
        let mut t = trim();
        let night = |t: u32, x: u32, y: u32| match (x, y) {
            (300..340, 30..60) => 230,
            (_, 0..180) => 18 + noise(t, x, y),
            _ => picture(t, x, y),
        };
        let l = run(&mut t, 90, night);
        assert_eq!((l.width, l.height), (W, H), "{:?}", t.decision());
    }

    #[test]
    fn a_caption_in_the_foot_band_keeps_that_side() {
        let mut t = trim();
        let bands = letterbox(46, None);
        let caption = |t: u32, x: u32, y: u32| match (x, y) {
            (200..440, 330..340) if t >= 12 && (x / 6) % 2 == 0 => 235,
            _ => bands(t, x, y),
        };
        let l = run(&mut t, 80, caption);
        let b = t.decision().expect("decided");
        assert_eq!(b.foot, 0, "{b:?}");
        assert!(near(b.top, 46), "{b:?}");
        assert_eq!(l.height + (l.luma.at / l.luma.row) as u32, H);
    }

    #[test]
    fn one_frame_decides_nothing() {
        let mut t = trim();
        let l = run(&mut t, EVERY * (EVIDENCE - 1), letterbox(46, None));
        assert_eq!((t.decision(), l.height), (None, H));
    }

    #[test]
    fn a_larger_stream_keeps_the_bands_doubled_without_looking_again() {
        let mut t = trim();
        run(&mut t, 80, letterbox(46, None));
        t.sought();
        let looked = t.looked;
        let (l, raw) = frame(1280, 720, |x, y| picture(0, x, y));
        let cut = t.laid(l, &raw, false);
        assert_eq!(t.looked, looked);
        assert!(near((cut.luma.at / cut.luma.row) as u32, 92) && near(cut.height, 536), "{cut:?}");
    }

    #[test]
    fn a_kept_answer_starts_cut_and_widens_when_picture_shows_in_a_band() {
        let mut t = Trim::new("test", "kept-and-widened");
        run(&mut t, 80, letterbox(46, None));
        t.sought();
        let mut again = Trim::new("test", "kept-and-widened");
        let (l, raw) = frame(W, H, |x, y| letterbox(46, None)(0, x, y));
        assert!(near(again.laid(l, &raw, false).height, 268));
        let l = run(&mut again, RECHECK + 2, |t, x, y| if y >= H - 46 { 200 } else { letterbox(46, None)(t, x, y) });
        assert!(near((l.luma.at / l.luma.row) as u32, 46) && l.height + (l.luma.at / l.luma.row) as u32 == H, "{l:?}");
        assert!(kept_for("kept-and-widened").is_none());
    }

    #[test]
    fn kept_bands_are_read_back_as_written_and_broken_lines_are_left_out() {
        let b = Bands { top: 46, foot: 46, left: 0, right: 0, width: 640, height: 360 };
        let k =
            vec![("abc".to_owned(), b), ("whole".to_owned(), Bands { width: 1280, height: 720, ..Bands::default() })];
        let text = write_kept(&k);
        assert_eq!(read_kept(&text), k);
        assert_eq!(read_kept("x\t1\t2\n\t1\t1\t1\t1\t1\t1\ny\ta\t1\t1\t1\t1\t1\n"), []);
    }

    #[test]
    fn a_decision_waits_for_a_cut_of_scene() {
        let mut t = trim();
        let still = letterbox(46, None);
        let l = run(&mut t, 38, |_, x, y| still(1, x, y));
        assert!(t.decision().is_some_and(|b| !b.none()));
        assert_eq!(l.height, H);
    }

    #[test]
    fn dark_at_the_edges_of_one_scene_only_is_never_cut() {
        let mut t = trim();
        let banded = letterbox(46, None);
        for n in 0..200 {
            let (l, raw) = frame(W, H, |x, y| if n < 20 { banded(n, x, y) } else { picture(n, x, y) });
            assert_eq!(t.laid(l, &raw, false).height, H, "frame {n}");
        }
        assert_eq!(t.decision(), Some(Bands { width: W, height: H, ..Bands::default() }));
    }

    #[test]
    fn a_decision_is_not_shown_on_a_cut_to_black() {
        let mut t = trim();
        let banded = letterbox(46, None);
        let l = run(&mut t, 60, |n, x, y| if n < 38 { banded(1, x, y) } else { 16 });
        assert_eq!(l.height, H);
        let l = run(&mut t, 2, |n, x, y| banded(30 + n, x, y));
        assert!(near(l.height, 268), "{l:?}");
    }

    /// Frames of real videos made with ffmpeg: raw frames in files `<name>.<w>x<h>.nv12`, in the folder named
    /// by `DJS_BANDS`.
    #[test]
    #[ignore = "needs frames made by ffmpeg"]
    fn real_videos() {
        let dir = std::env::var("DJS_BANDS").expect("DJS_BANDS");
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            let size = name.split('.').nth(1).unwrap();
            let (w, h) = size.split_once('x').unwrap();
            let (w, h): (u32, u32) = (w.parse().unwrap(), h.parse().unwrap());
            let data = std::fs::read(&f).unwrap();
            let mut t = trim();
            let l = Layout::guessed(w, h, w as usize, h as usize, true);
            let mut cut = l;
            for (i, plane) in data.chunks_exact((w * h * 3 / 2) as usize).enumerate() {
                for _ in 0..EVERY {
                    cut = t.laid(l, plane, false);
                }
                if i == 0 {
                    t.sought();
                }
            }
            t.sought();
            if let Some(last) = data.chunks_exact((w * h * 3 / 2) as usize).last() {
                cut = t.laid(l, last, false);
            }
            let (top, left) = (cut.luma.at / cut.luma.row, cut.luma.at % cut.luma.row);
            println!(
                "{name}: {:?}, shown {}x{} from column {left} and line {top}, {} frames looked at",
                t.decision(),
                cut.width,
                cut.height,
                t.looked
            );
        }
    }

    #[test]
    fn side_bands_are_decided_within_half_a_second() {
        let mut t = trim();
        run(
            &mut t,
            EVERY * (EVIDENCE - 1) + 1,
            |t, x, y| if !(80..W - 80).contains(&x) { 16 } else { picture(t, x, y) },
        );
        assert!(t.decision().is_some_and(|b| near(b.left, 80) && near(b.right, 80)), "{:?}", t.decision());
    }

    #[test]
    fn picture_in_one_side_band_shows_both_sides_whole() {
        let mut t = trim();
        let sides = |t: u32, x: u32, y: u32| if !(80..W - 80).contains(&x) { 16 } else { picture(t, x, y) };
        run(&mut t, 40, sides);
        assert!(t.decision().is_some_and(|b| b.left > 0 && b.right > 0));
        let l = run(&mut t, RECHECK + 2, |t, x, y| if x >= W - 80 { 200 } else { sides(t, x, y) });
        assert_eq!(l.width, W, "{l:?}");
    }

    /// Side bars as a phone log showed (117 of 1280), in 640: 58 columns each side, the picture's edge soft.
    fn pillar(t: u32, x: u32, y: u32) -> u8 {
        match x {
            x if !(58..W - 58).contains(&x) => 16 + noise(t, x, y),
            _ => picture(t, x, y),
        }
    }

    #[test]
    fn side_bars_with_a_logo_in_one_are_cut_alike() {
        let mut t = trim();
        let logo = |t: u32, x: u32, y: u32| {
            if (10..40).contains(&x) && (300..320).contains(&y) { 230 } else { pillar(t, x, y) }
        };
        let l = run(&mut t, 80, logo);
        let b = t.decision().expect("decided");
        assert!(near(b.left, 58) && b.left == b.right, "{b:?}");
        assert!(near(l.width, W - 116), "{l:?}");
    }

    #[test]
    fn a_line_with_a_logo_and_its_halo_over_a_tenth_is_still_a_bar() {
        let mut v = [17u8; ACROSS];
        v[5] = 235;
        v[6] = 40;
        v[7] = 33;
        assert!(flat_black(&mut v.clone(), 16), "a tenth lit or dim is left out");
        v[8] = 200;
        assert!(!flat_black(&mut v.clone(), 16), "more than a tenth is picture");
        let mut grey = [16u8; ACROSS];
        for (i, g) in grey.iter_mut().enumerate() {
            *g = 16 + (i as u8 % 4) * 6;
        }
        assert!(!flat_black(&mut grey, 16), "a dark gradient is no bar");
        assert!(!flat_black(&mut [60u8; ACROSS], 16), "flat grey is no bar");
    }

    /// The phone log's 9MM: bars at the top and foot (33 of 360) and at the sides, a channel's logo with a dim
    /// halo in the right bar on every frame.
    fn boxed_with_logo(t: u32, x: u32, y: u32) -> u8 {
        match (x, y) {
            (596..620, 304..328) => 235,
            (592..624, 300..332) => 40,
            (x, y) if !(58..W - 58).contains(&x) || !(33..H - 33).contains(&y) => 16 + noise(t, x, y),
            _ => picture(t, x, y),
        }
    }

    #[test]
    fn a_logo_in_a_side_bar_leaves_all_four_bars_cut() {
        let mut t = trim();
        let l = run(&mut t, 80, boxed_with_logo);
        let b = t.decision().expect("decided");
        assert!(near(b.left, 58) && near(b.right, 58), "{b:?}");
        assert!(near(b.top, 33) && near(b.foot, 33), "{b:?}");
        assert!(near(l.width, W - 116) && near(l.height, H - 66), "{l:?}");
    }

    #[test]
    fn a_half_clear_watermark_in_a_side_bar_leaves_it_cut() {
        let mut t = trim();
        let mark = |t: u32, x: u32, y: u32| match (x, y) {
            (8..50, 22..52) => 16 + 18 + (x % 3) as u8 * 9,
            _ => pillar(t, x, y),
        };
        let l = run(&mut t, 80, mark);
        let b = t.decision().expect("decided");
        assert!(near(b.left, 58) && b.left == b.right, "{b:?}");
        assert!(near(l.width, W - 116), "{l:?}");
    }

    #[test]
    fn read_by_the_gpu_plain_side_bars_are_cut_within_five_frames() {
        let mut t = trim();
        t.watch();
        let l = run(&mut t, EVIDENCE, pillar);
        assert!(near(l.width, W - 116), "{l:?} {:?}", t.decision());
    }

    #[test]
    fn a_few_columns_of_picture_into_a_cut_bar_keep_it_cut() {
        let mut t = trim();
        t.watch();
        run(&mut t, 20, pillar);
        let edgy = |t: u32, x: u32, y: u32| if (54..58).contains(&x) { 60 } else { pillar(t, x, y) };
        let l = run(&mut t, 100, edgy);
        assert!(near(l.width, W - 116), "{l:?}");
        let l = run(&mut t, 2, picture);
        assert_eq!(l.width, W, "picture all through a bar shows at once");
    }

    #[test]
    fn a_dark_scene_with_a_dark_side_is_not_cut() {
        let mut t = trim();
        let dark = |t: u32, x: u32, y: u32| if x < 120 { 16 + noise(t, x, y) } else { picture(t, x, y) };
        let l = run(&mut t, 80, dark);
        assert_eq!(l.width, W, "{:?}", t.decision());
    }
}
