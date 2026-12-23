//! A track separated piece by piece around a stem model's network, from where the DJ plays: overlapping pieces,
//! each readied, run and brought back to sound on threads of their own, blended where they overlap.

/// The stems' order, the engine's own.
pub const SOURCES: [&str; 4] = ["drums", "bass", "other", "vocals"];

/// A stem model as [`separate`] runs it: a piece readied for its network, run on the chip, and its stems back.
pub trait Model: Sync {
    /// A piece readied for the network.
    type Piece: Send;
    /// What the network gave for a piece.
    type Out: Send;
    /// Frames in a piece.
    const SEGMENT: usize;
    /// The piece for a mix laid channel after channel, each zero-padded to [`Self::SEGMENT`] frames.
    fn prepare(&self, mix: Vec<f32>) -> Self::Piece;
    /// The network on the piece; None where it failed.
    fn run(&self, piece: &Self::Piece) -> Option<Self::Out>;
    /// The piece's stems in [`SOURCES`] order, [`Self::SEGMENT`] frames of each channel.
    fn finish(&self, piece: Self::Piece, out: Self::Out) -> [[Vec<f32>; 2]; 4];
}

/// How much frame `i` of a piece of `segment` frames counts where pieces overlap: a triangle, its edges least.
fn weight(i: usize, segment: usize) -> f32 {
    let half = segment / 2;
    if i < half {
        (i + 1) as f32 / half as f32
    } else {
        (segment - i) as f32 / half as f32
    }
}

/// One piece ready for the network: its frames (silence before frame 0 counted in `skip`) and its input.
struct Prepared<P> {
    p: usize,
    skip: usize,
    channels: [Vec<f32>; 2],
    piece: P,
}

fn prepare<M: Model>(model: &M, p: usize, skip: usize, channels: [Vec<f32>; 2]) -> Prepared<M::Piece> {
    let n = channels[0].len();
    let mut mix = vec![0.0; 2 * M::SEGMENT];
    mix[..n].copy_from_slice(&channels[0]);
    mix[M::SEGMENT..M::SEGMENT + n].copy_from_slice(&channels[1]);
    Prepared { p, skip, channels, piece: model.prepare(mix) }
}

/// A piece's stems from the network's output, in [`SOURCES`] order, its silence before frame 0 dropped.
fn finish<M: Model>(model: &M, x: Prepared<M::Piece>, out: M::Out) -> Vec<[Vec<f32>; 2]> {
    let Prepared { channels, skip, piece, .. } = x;
    let n = channels[0].len();
    let mut stems = model.finish(piece, out);
    // "Other" is what the rest leave: the stems add up to the mix exactly, its highs above the model's included.
    for c in 0..2 {
        for i in 0..n {
            stems[2][c][i] = channels[c][i] - stems[0][c][i] - stems[1][c][i] - stems[3][c][i];
        }
    }
    stems
        .map(|s| {
            s.map(|mut c| {
                c.truncate(n);
                c.drain(..skip);
                c
            })
        })
        .into()
}

/// Separates a stereo track at the model's rate (`len` frames, got by `read(start, end)`) in pieces from frame
/// `from`: that one, the one before, then on and back. `ready` has each `chunk` of stems, `lead` frames before it,
/// once its pieces are done. False if `ready` stopped it or the network failed.
pub fn separate<M: Model>(
    model: &M,
    len: usize,
    read: impl Fn(usize, usize) -> [Vec<f32>; 2] + Sync,
    from: usize,
    chunk: usize,
    lead: usize,
    mut ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
) -> bool {
    if len == 0 {
        return true;
    }
    let segment = M::SEGMENT;
    // Pieces start this far apart: a quarter of each overlaps the next, as Demucs splits a track.
    let stride = segment * 3 / 4;
    let from = from.min(len - 1);
    // Pieces start at `from` plus whole strides, the first reaching back to frame 0.
    let before = from.div_ceil(stride);
    let origin = from as isize - (before * stride) as isize;
    let pieces = (len as isize - origin).max(1) as usize;
    let pieces = pieces.saturating_sub(segment - stride).div_ceil(stride).max(1);
    let start = |p: usize| origin + (p * stride) as isize;
    let span = |p: usize| (start(p).max(0) as usize, ((start(p) + segment as isize).max(0) as usize).min(len));
    let overlaps = |p: usize, (a, b): (usize, usize)| {
        let (s, e) = span(p);
        s < b && e > a
    };
    let chunks = len.div_ceil(chunk);
    let range = |k: usize| (k * chunk, ((k + 1) * chunk).min(len));
    let mut local: Vec<Option<Vec<[Vec<f32>; 2]>>> = (0..pieces).map(|_| None).collect();
    let mut finished = vec![false; pieces];
    let mut sent = vec![false; chunks];
    let here = before.min(pieces - 1);
    let order = std::iter::once(here)
        .chain(here.checked_sub(1))
        .chain(here + 1..pieces)
        .chain((0..here.saturating_sub(1)).rev());
    // A piece's stems laid in, and every chunk they complete handed over.
    let mut take = |p: usize, stems: Vec<[Vec<f32>; 2]>| -> bool {
        local[p] = Some(stems);
        finished[p] = true;
        for (k, sent) in sent.iter_mut().enumerate() {
            let (a, b) = range(k);
            if *sent || !(0..pieces).filter(|&q| overlaps(q, (a, b))).all(|q| finished[q]) {
                continue;
            }
            *sent = true;
            let a = a.saturating_sub(lead);
            let mut parts: Vec<[Vec<f32>; 2]> =
                (0..SOURCES.len()).map(|_| [vec![0.0; b - a], vec![0.0; b - a]]).collect();
            let mut weights = vec![0.0f32; b - a];
            for (q, l) in local.iter().enumerate() {
                let Some(l) = l else { continue };
                let (qs, qe) = span(q);
                let edge = (qs as isize - start(q)) as usize;
                let (lo, hi) = (a.max(qs), b.min(qe));
                for i in lo..hi.max(lo) {
                    let w = weight(i - qs + edge, segment);
                    weights[i - a] += w;
                    for (part, stem) in parts.iter_mut().zip(l) {
                        for (dst, src) in part.iter_mut().zip(stem) {
                            dst[i - a] += w * src[i - qs];
                        }
                    }
                }
            }
            for part in &mut parts {
                for ch in part.iter_mut() {
                    for (d, w) in ch.iter_mut().zip(&weights) {
                        *d /= w.max(1e-8);
                    }
                }
            }
            let view = parts.iter().map(|[l, r]| [&l[..], &r[..]]).collect();
            if !ready(k, view) {
                return false;
            }
        }
        for (q, l) in local.iter_mut().enumerate() {
            if l.is_some() && (0..chunks).all(|k| sent[k] || !overlaps(q, range(k))) {
                *l = None;
            }
        }
        true
    };
    let failed = std::sync::atomic::AtomicBool::new(false);
    let failed = &failed;
    // The NPU runs one piece while one thread readies the next and another brings the last back to sound.
    std::thread::scope(|scope| {
        let (to_net, prepared) = std::sync::mpsc::sync_channel::<Prepared<M::Piece>>(1);
        let (to_back, ran) = std::sync::mpsc::sync_channel::<(Prepared<M::Piece>, M::Out)>(1);
        let (to_take, back) = std::sync::mpsc::sync_channel::<(usize, Vec<[Vec<f32>; 2]>)>(pieces);
        let read = &read;
        scope.spawn(move || {
            for p in order {
                let (s, e) = span(p);
                let [l, r] = read(s, e);
                // A piece reaching before frame 0 has silence there.
                let skip = (-start(p)).max(0) as usize;
                let pad = |x: Vec<f32>| if skip == 0 { x } else { std::iter::repeat_n(0.0, skip).chain(x).collect() };
                if to_net.send(prepare(model, p, skip, [pad(l), pad(r)])).is_err() {
                    return;
                }
            }
        });
        scope.spawn(move || {
            for (x, out) in ran {
                let p = x.p;
                if to_take.send((p, finish(model, x, out))).is_err() {
                    return;
                }
            }
        });
        scope.spawn(move || {
            for x in prepared {
                let Some(out) = model.run(&x.piece) else {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return;
                };
                if to_back.send((x, out)).is_err() {
                    return;
                }
            }
        });
        // Each piece's stems are laid in the moment they are back, so the playhead's chunk waits on nothing else.
        let mut n = 0;
        for (p, stems) in back {
            if !take(p, stems) {
                return false;
            }
            n += 1;
        }
        n == pieces && !failed.load(std::sync::atomic::Ordering::Relaxed)
    })
}
