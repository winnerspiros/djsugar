//! A track split into overlapping pieces for a stems network, its stems handed back a chunk at a time: one thread
//! readies the next piece while the network runs one and another brings the last back to sound.

/// A stems network on pieces of one length, with whatever transforms it needs around it.
pub trait Pieces: Sync {
    /// A piece ready for the network.
    type Ready: Send;
    /// What the network gave for one.
    type Ran: Send;
    /// Frames in a piece.
    fn segment(&self) -> usize;
    /// Frames from the start of one piece to the next.
    fn stride(&self) -> usize;
    /// How much frame `i` of a piece counts where pieces overlap.
    fn weight(&self, i: usize) -> f32;
    /// A piece of [`Self::segment`] frames, left and right, readied for the network.
    fn prepare(&self, mix: [&[f32]; 2]) -> Self::Ready;
    fn run(&self, ready: &Self::Ready) -> Option<Self::Ran>;
    /// The piece's stems, `[stem][channel]` of [`Self::segment`] frames in [`SOURCES`] order; "other" is made here.
    fn finish(&self, ready: Self::Ready, ran: Self::Ran) -> [[Vec<f32>; 2]; 4];
}

/// The stems, in their order.
pub const SOURCES: [&str; 4] = ["drums", "bass", "other", "vocals"];

/// Separates a 44.1 kHz stereo track (`len` frames, got by `read(start, end)`) in pieces from frame `from`: that one,
/// the one before, then on and back. `ready` has each `chunk` of stems, `lead` frames before it, once its pieces are
/// done. False if `ready` stopped it or the network failed.
pub fn in_chunks<P: Pieces>(
    net: &P,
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
    let (segment, stride) = (net.segment(), net.stride());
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
                    let w = net.weight(i - qs + edge);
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
    /// A piece on its way: its index, the silence before frame 0, its frames, and the mix zero-padded.
    type Piece = (usize, usize, usize, [Vec<f32>; 2]);
    let failed = std::sync::atomic::AtomicBool::new(false);
    let failed = &failed;
    std::thread::scope(|scope| {
        let (to_net, prepared) = std::sync::mpsc::sync_channel::<(Piece, P::Ready)>(1);
        let (to_back, ran) = std::sync::mpsc::sync_channel::<(Piece, P::Ready, P::Ran)>(1);
        let (to_take, back) = std::sync::mpsc::sync_channel::<(usize, Vec<[Vec<f32>; 2]>)>(pieces);
        let read = &read;
        scope.spawn(move || {
            for p in order {
                let (s, e) = span(p);
                // A piece reaching before frame 0 has silence there.
                let skip = (-start(p)).max(0) as usize;
                let mix = read(s, e).map(|x| {
                    let mut v = vec![0.0; segment];
                    v[skip..skip + x.len()].copy_from_slice(&x);
                    v
                });
                let ready = net.prepare([&mix[0], &mix[1]]);
                if to_net.send(((p, skip, skip + e - s, mix), ready)).is_err() {
                    return;
                }
            }
        });
        scope.spawn(move || {
            for (piece, ready) in prepared {
                let Some(ran) = net.run(&ready) else {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return;
                };
                if to_back.send((piece, ready, ran)).is_err() {
                    return;
                }
            }
        });
        scope.spawn(move || {
            for ((p, skip, n, mix), ready, ran) in ran {
                let mut stems = net.finish(ready, ran);
                // "Other" is what the rest leave: the stems add up to the mix exactly, its highs above the model's.
                for c in 0..2 {
                    for i in 0..n {
                        stems[2][c][i] = mix[c][i] - stems[0][c][i] - stems[1][c][i] - stems[3][c][i];
                    }
                }
                let stems = stems.map(|s| {
                    s.map(|mut c| {
                        c.truncate(n);
                        c.drain(..skip);
                        c
                    })
                });
                if to_take.send((p, stems.into())).is_err() {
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
