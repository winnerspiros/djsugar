"""Action decoder v2/v3 detectors (used by act.py decode).

Everything works on a log-frequency power spectrogram (24 bins an octave, 100 Hz - 10 kHz, the same hop as act.py):
- place(): a song stem's spectrogram laid into mix time by its segments.
- rate_track(): the deck's playback rate frame by frame, found by aligning the mix stem against its song with a
  pitch shift that follows the rate (a scratch or a brake moves pitch with speed). Viterbi over (song position, rate).
- tail_shape(): echo or reverb from the tail's envelope: repeats at a beat fraction (echo, with time and feedback) or
  one smooth decay (reverb, with its dB/s).
- sample_bank() / match_samples(): one-shots (DJ Sugar's built-in pads and the common DJ ones) found in the
  residual by sliding normalised cross-correlation over the whole window.
- mod_profile(): how much a stem's fine spectral shape moves against its song, per half octave (flanger /
  phaser, free of the LFO's phase).
- fine_env() / gate_mod() / cuts(): a deck's 6 ms level, beat-locked gating, fast whole-deck level cuts
  (crossfader / transformer) told apart from a beat-locked gate.
- offset_support(): onset-envelope match of a stem for a song offset (jump jitter check).
"""
import glob
import math
import os

import numpy as np

SR = 22050
HOP = 512
NF = 2048
FPS = SR / HOP
BPO = 24
FMIN, FMAX = 100.0, 10000.0
NLF = int(BPO * math.log2(FMAX / FMIN))
LF_HZ = FMIN * 2 ** (np.arange(NLF) / BPO)
FHOP = 128  # fine envelope hop (gate / crossfader cuts)
FFPS = SR / FHOP


def _weights():
    f = np.linspace(0, SR / 2, NF // 2 + 1)
    W = np.zeros((NLF, len(f)), np.float32)
    for i, c in enumerate(LF_HZ):
        lo, hi = c * 2 ** (-1 / BPO), c * 2 ** (1 / BPO)
        w = np.maximum(0, 1 - np.abs(np.log2(np.maximum(f, 1e-3) / c)) * BPO)
        if w.sum() == 0:
            w[np.argmin(np.abs(f - c))] = 1
        W[i] = w / w.sum()
        del lo, hi
    return W


W_LF = _weights()


def lfspec(y, chunk=8192):
    """Log-frequency power (NLF, frames), frames centred like librosa (hop 512)."""
    y = np.asarray(y, np.float32)
    nfr = 1 + len(y) // HOP
    yp = np.pad(y, (NF // 2, NF // 2))
    win = np.hanning(NF).astype(np.float32)
    out = np.zeros((NLF, nfr), np.float32)
    for a in range(0, nfr, chunk):
        b = min(nfr, a + chunk)
        idx = (np.arange(a, b) * HOP)[:, None] + np.arange(NF)[None, :]
        idx = np.minimum(idx, len(yp) - 1)
        S = np.abs(np.fft.rfft(yp[idx] * win, axis=1)) ** 2
        out[:, a:b] = (W_LF @ S.T.astype(np.float32))
    return out


def song_frame_map(segs, nfr):
    """Mix frame -> song frame (float, NaN where the layer is silent)."""
    u = np.full(nfr, np.nan)
    t = np.arange(nfr) / FPS
    for song_t0, mix_t0, dur, rate in segs:
        m = (t >= mix_t0) & (t < mix_t0 + dur)
        u[m] = (song_t0 + (t[m] - mix_t0) * rate) * FPS
    return u


def place(L, segs, nfr):
    u = song_frame_map(segs, nfr)
    out = np.zeros((L.shape[0], nfr), np.float32)
    ok = np.isfinite(u) & (u >= 0) & (u < L.shape[1] - 1)
    out[:, ok] = L[:, np.round(u[ok]).astype(int)]
    return out


def _norm(X):
    X = np.sqrt(np.maximum(X, 0))
    return X / (np.linalg.norm(X, axis=0, keepdims=True) + 1e-9)


def shift_bins(X, k):
    """Content moved up k (fractional) bins along frequency."""
    if abs(k) < 1e-6:
        return X
    i = np.arange(X.shape[0]) - k
    lo = np.floor(i).astype(int)
    fr = (i - lo)[:, None]
    ok = (lo >= 0) & (lo + 1 < X.shape[0])
    out = np.zeros_like(X)
    out[ok] = X[lo[ok]] * (1 - fr[ok]) + X[lo[ok] + 1] * fr[ok]
    return out


RATES = np.array([-3.0, -2.0, -1.5, -1.0, -0.6, -0.3, 0.3, 0.6, 0.85, 1.0, 1.2, 1.5, 2.0])


def rate_track(Lm, Ls, u_nom, rates=RATES, span_s=2.0, lam=0.08):
    """Lm: mix stem (NLF, T) over the region; Ls: the song stem (NLF, song frames); u_nom: nominal song frame per
    region frame. Returns (rate per frame, similarity per frame along the path, similarity of nominal play)."""
    T = Lm.shape[1]
    span = int(span_s * FPS)
    u_lo = int(max(0, np.nanmin(u_nom) - span))
    u_hi = int(min(Ls.shape[1] - 1, np.nanmax(u_nom) + span))
    if u_hi - u_lo < 8 or T < 4:
        return None
    S = Ls[:, u_lo:u_hi + 1]
    M = _norm(Lm)
    sims = np.stack([(M.T @ _norm(shift_bins(S, BPO * math.log2(abs(r))))) for r in rates])  # R x T x U
    U = sims.shape[2]
    nom = np.array([sims[list(rates).index(1.0), i, int(np.clip(round(u_nom[i] - u_lo), 0, U - 1))]
                    for i in range(T)])
    R = len(rates)
    pen = lam * np.abs(rates[:, None] - rates[None, :])  # from r to r'
    uu = np.arange(U)
    V = sims[:, 0, :].copy()
    # start near the nominal place
    V -= 0.002 * np.abs(uu[None, :] - (u_nom[0] - u_lo))
    back_r = np.zeros((T, R, U), np.int8)
    for i in range(1, T):
        # each rate moves the song position by r frames a frame; a frame of slack either way
        Vs = np.empty_like(V)
        for k, r in enumerate(rates):
            Vk = np.interp(uu - r, uu, V[k], left=-1e9, right=-1e9)
            Vs[k] = np.maximum(np.maximum(Vk, np.r_[Vk[1:], -1e9]), np.r_[-1e9, Vk[:-1]])
        cand = Vs[:, None, :] - pen[:, :, None]  # r x r' x U
        back_r[i] = np.argmax(cand, 0)
        V = cand.max(0) + sims[:, i, :]
    k, u = np.unravel_index(np.argmax(V), V.shape)
    path_r = np.zeros(T, int)
    path_s = np.zeros(T)
    for i in range(T - 1, -1, -1):
        path_r[i] = k
        path_s[i] = sims[k, i, int(np.clip(u, 0, U - 1))]
        if i:
            kp = back_r[i, k, int(np.clip(u, 0, U - 1))]
            u = int(np.clip(round(u - rates[kp]), 0, U - 1))
            k = kp
    return rates[path_r], path_s, nom


def _runs(m):
    """Lengths of the runs of True in m."""
    out, n = [], 0
    for v in m:
        if v:
            n += 1
        elif n:
            out.append(n)
            n = 0
    return out + ([n] if n else [])


def classify_rate(rate, sim, nom, beat_frames, on=None):
    """scratch / brake / backspin / None from a rate trace (frames at FPS), and the similarity gained over plain
    play at the nominal place; `on`: the frames where the deck sounds (the rest says nothing about its rate)."""
    stopped = False
    if on is not None and on.sum() >= 6:
        stopped = bool(on[-max(2, len(on) // 6):].mean() < 0.2)  # the deck falls silent before the window ends
        last = int(np.flatnonzero(on)[-1]) + 1
        rate, sim, nom = rate[:last][on[:last]], sim[:last][on[:last]], nom[:last][on[:last]]
    gain = float(np.mean(sim - nom))
    if gain < 0.04 or len(rate) < 6:
        return None, gain
    sm = np.array([np.median(rate[max(0, i - 2):i + 3]) for i in range(len(rate))])
    neg_runs = [n for n in _runs(rate < 0) if n >= 2]
    neg_frac = float(np.mean(sm < 0))
    T = len(rate)
    head, tail3 = sm[:max(2, T // 4)], sm[-max(2, T // 3):]
    if stopped and neg_frac < 0.25 and np.median(head) >= 0.85 and np.median(tail3) <= 0.6:
        return "brake", gain  # slowing down into silence (before scratch: the blips of a stop are not flips)
    if len(neg_runs) >= 2 or (neg_runs and np.abs(np.diff(sm)).mean() > 0.25 and neg_frac < 0.6):
        return "scratch", gain
    if neg_frac > 0.4 and np.median(rate[sm < 0]) <= -0.9 and len(neg_runs) <= 1:
        return "backspin", gain
    tail = sm[-max(2, T // 4):]
    if neg_frac < 0.15 and np.median(head) >= 0.85 and np.median(tail) <= 0.35:
        return "brake", gain
    return None, gain


def tail_shape(env_db, beat_frames, fracs=(0.25, 0.5, 0.75, 1.0, 1.5)):
    """env_db: tail envelope in dB from the moment the dry stem stops. Repeats at a beat fraction -> echo (time in
    beats, feedback as level ratio per repeat); else a smooth decay -> reverb (dB/s)."""
    x = np.asarray(env_db, float)
    best = (0.0, None, None)
    for f in fracs:
        P = f * beat_frames
        if P < 3:
            continue
        ks = [k for k in range(1, 8) if int(round(k * P)) + 1 < len(x)]
        if len(ks) < 2:
            continue
        pk = np.array([x[max(0, int(round(k * P)) - 1):int(round(k * P)) + 2].max() for k in ks])
        tr = np.array([x[int(round((k - 0.5) * P))] for k in ks])
        contrast = float(np.median(pk - tr))
        if contrast > best[0]:
            best = (contrast, f, pk)
    t = np.arange(len(x)) / FPS
    ok = np.isfinite(x)
    slope = float(np.polyfit(t[ok], x[ok], 1)[0]) if ok.sum() > 3 else 0.0
    # smoothness of the decay: residual around the line
    resid = float(np.std(x[ok] - np.polyval(np.polyfit(t[ok], x[ok], 1), t[ok]))) if ok.sum() > 3 else 99.0
    out = {"comb_contrast_db": round(best[0], 2), "decay_db_s": round(slope, 1), "line_resid_db": round(resid, 2)}
    if best[1] is not None and best[0] >= 3.0:
        pk = best[2]
        per_rep = float(np.polyfit(np.arange(len(pk)), pk, 1)[0]) if len(pk) >= 2 else -6.0
        out.update(kind="echo", echo_beats=best[1], feedback=round(float(np.clip(10 ** (per_rep / 20), 0, 1)), 2),
                   db_per_repeat=round(per_rep, 1))
    else:
        out.update(kind="reverb", rt60_s=round(float(60 / max(-slope, 1e-3)), 2) if slope < 0 else None)
    return out


# ---------------------------------------------------------------- samples
EXTRA_ONE_SHOTS = ("airhorn", "horn", "siren", "rewind", "gun", "9mm", "ak47", "shot", "laser", "scratch", "vinyl",
                   "another-one", "bombaclat", "vocal", "tag", "yeah", "hey")


DRUM_PADS = ("kick", "snare", "clap", "hat_", "rim", "tom", "crash", "808")


def sample_bank(dirs, max_s=2.0, load=None):
    bank = []
    for d in dirs:
        for p in sorted(glob.glob(os.path.join(d, "*"))):
            if not p.lower().endswith((".ogg", ".wav", ".flac", ".mp3", ".opus")):
                continue
            try:
                y = load(p)
            except Exception:
                continue
            y = y[:int(max_s * SR)]
            if len(y) < 0.08 * SR or np.abs(y).max() < 1e-4:
                continue
            L = lfspec(y)
            e = L.sum(0)
            on = np.where(e > e.max() * 1e-3)[0]
            if not len(on):
                continue
            L = L[:, on[0]:on[-1] + 1]
            name = os.path.splitext(os.path.basename(p))[0]
            if any(w in name.lower() for w in DRUM_PADS):
                continue  # a lone drum hit can't be told from the songs' own drums in the residual
            bank.append({"name": name, "path": p, "L": L,
                         "dj_one_shot": any(k in name.lower() for k in EXTRA_ONE_SHOTS)})
    return bank


def _xcorr_time(X, K):
    """sum over bins of correlation of X (B,T) with kernel K (B,L), valid starts 0..T-1 (zero padded)."""
    B, T = X.shape
    L = K.shape[1]
    n = 1 << int(math.ceil(math.log2(T + L)))
    FX = np.fft.rfft(X, n, axis=1)
    FK = np.fft.rfft(K[:, ::-1], n, axis=1)
    c = np.fft.irfft((FX * FK).sum(0), n)
    return c[L - 1:L - 1 + T]


def _lift(X, floor):
    return np.maximum(np.log((X + 1e-12) / (floor + 1e-12)), 0).astype(np.float32)


def match_samples(RES, bank, threshold=0.6, margin=0.02, min_gap_s=0.25, rise_db=6.0):
    """Normalised cross-correlation of each bank sample with the residual over the whole window, on log power
    above each band's median (so the steady residual of separation counts as nothing). Returns hits
    [{t, name, score, second, gain_db}] where one sample beats every other and the residual rises at least
    `rise_db` over its surroundings."""
    floor = np.median(RES, 1, keepdims=True)
    X = _lift(RES, floor)
    T = X.shape[1]
    csum = np.concatenate([np.zeros(1), np.cumsum((X ** 2).sum(0))])
    best = np.zeros(T)
    second = np.zeros(T)
    who = np.full(T, -1)
    for j, s in enumerate(bank):
        K = _lift(s["L"], s["L"].max() * 1e-4)
        L = K.shape[1]
        if L >= T or not K.any():
            continue
        num = _xcorr_time(X, K)
        en = csum[np.minimum(np.arange(T) + L, T)] - csum[:T]
        cos = num / (np.linalg.norm(K) * np.sqrt(np.maximum(en, 1e-12)))
        cos[T - L:] = 0
        up = cos > best
        second = np.where(up, best, np.maximum(second, cos))
        who = np.where(up, j, who)
        best = np.where(up, cos, best)
    e = RES.sum(0)
    w = int(2 * FPS)
    ce = np.concatenate([np.zeros(1), np.cumsum(e)])
    around = np.array([(ce[min(T, i + w)] - ce[max(0, i - w)]) / (min(T, i + w) - max(0, i - w)) for i in range(T)])
    hits = []
    taken = np.zeros(T, bool)
    gap = int(min_gap_s * FPS)
    for i in np.argsort(-best):
        if best[i] < threshold:
            break
        if taken[max(0, i - gap):i + gap].any() or best[i] - second[i] < margin:
            continue
        s = bank[who[i]]
        L = s["L"].shape[1]
        here = e[i:i + max(2, min(L, int(0.3 * FPS)))].mean()
        if 10 * np.log10((here + 1e-12) / (around[i] + 1e-12)) < rise_db - 3.0 and \
                10 * np.log10((here + 1e-12) / (np.median(e) + 1e-12)) < rise_db:
            continue
        seg = RES[:, i:i + L]
        K = s["L"][:, :seg.shape[1]]
        g = float((seg * K).sum() / ((K ** 2).sum() + 1e-20))
        # how much of the residual over the sample's span it explains (magnitudes, least-squares gain)
        am, km = np.sqrt(seg), np.sqrt(K)
        ev = 1 - float(((am - (am * km).sum() / ((km ** 2).sum() + 1e-20) * km) ** 2).sum() / ((am ** 2).sum() + 1e-20))
        hits.append({"frame": int(i), "t": i / FPS, "name": s["name"], "score": round(float(best[i]), 3),
                     "second": round(float(second[i]), 3), "gain_db": round(10 * math.log10(max(g, 1e-12)), 1),
                     "seconds": round(L / FPS, 2), "path": s["path"], "dj_one_shot": s["dj_one_shot"],
                     "explained": round(ev, 3)})
        taken[max(0, i - L):i + L] = True
    return sorted(hits, key=lambda h: h["t"])


# ---------------------------------------------------------------- flanger / phaser
MOD_EDGES = FMIN * 2 ** np.arange(0, 7.5, 0.5)  # half-octave bands for mod_profile


def mod_profile(Lmix, Lexp, a, b):
    """Per half-octave band, how much the fine spectral shape of the mix against its explanation moves over time
    (dB, std over frames of the 1-octave-detrended log ratio). Independent of the LFO's phase."""
    M, E = Lmix[:, a:b], Lexp[:, a:b]
    ok = E > E.max(0, keepdims=True) * 1e-3
    D = np.where(ok, 10 * np.log10((M + 1e-10) / (E + 1e-10)), np.nan)
    k = np.ones(BPO) / BPO
    R = []
    for t in range(D.shape[1]):
        d = D[:, t]
        g = np.isfinite(d)
        if g.sum() < 3 * BPO:
            continue
        dd = np.interp(np.arange(len(d)), np.where(g)[0], d[g])
        R.append(np.where(g, dd - np.convolve(dd, k, mode="same"), np.nan))
    if len(R) < 4:
        return None
    sd = np.nanstd(np.array(R), 0)
    band = np.searchsorted(MOD_EDGES, LF_HZ) - 1
    return np.array([np.nanmean(sd[band == i]) if (band == i).any() else 0.0 for i in range(len(MOD_EDGES) - 1)])


# ---------------------------------------------------------------- crossfader cuts vs gate
def fine_env(y, win=256):
    """Power envelope at FHOP (mean square over `win` samples, centred)."""
    c = np.concatenate([np.zeros(1), np.cumsum(np.asarray(y, np.float64) ** 2)])
    i = np.arange(0, len(y), FHOP)
    a, b = np.clip(i - win // 2, 0, len(y)), np.clip(i + win // 2, 0, len(y))
    return ((c[b] - c[a]) / np.maximum(b - a, 1)).astype(np.float32)


def gate_mod(x, beat_frames, divs=(2, 4, 8, 16)):
    """(amplitude dB, division) of the strongest beat-locked square-ish modulation of a level trace."""
    best = (0.0, None)
    for div in divs:
        per = beat_frames / div
        if per < 4:
            continue
        ph = np.exp(-2j * np.pi * np.arange(len(x)) / per)
        amp = 2 * abs((x * ph).mean())
        if amp > best[0]:
            best = (amp, div)
    return best


def cuts(level_db, beat_frames, depth=15.0):
    """Fast drops and returns of a whole deck's level (frames). Returns [(start, end, n_cuts, periodic, depth)]."""
    x = np.asarray(level_db, float)
    ref = np.nanpercentile(x, 80) if np.isfinite(x).any() else 0
    low = x < ref - depth
    edges = np.flatnonzero(np.diff(low.astype(int)) == 1) + 1
    out = []
    i = 0
    while i < len(edges):
        j = i
        while j + 1 < len(edges) and edges[j + 1] - edges[j] <= beat_frames:
            j += 1
        if j - i >= 1:
            iv = np.diff(edges[i:j + 1])
            periodic = bool(len(iv) >= 2 and np.std(iv) < 0.12 * np.mean(iv))
            # each cut must be sharp: within 2 frames from open to shut
            sharp = np.mean([x[max(0, e - 3)] - x[e] > depth * 0.8 for e in edges[i:j + 1]])
            if sharp >= 0.6:
                dd = float(np.nanmedian([ref - np.nanmin(x[e:e + 4]) for e in edges[i:j + 1]]))
                out.append((int(edges[i]), int(edges[j] + beat_frames // 4), j - i + 1, periodic, dd))
        i = j + 1
    return out


# ---------------------------------------------------------------- jump jitter
def onset_env(L):
    d = np.diff(np.log1p(1e3 * np.maximum(L, 0)), axis=1, prepend=0)
    return np.maximum(d, 0).sum(0)


def offset_support(om, os_, mix_a, mix_b, off_song_minus_mix, rate=1.0):
    """Correlation of the mix stem's onset envelope om[mix_a:mix_b] with the song's (os_) under a song offset."""
    a, b = int(mix_a), int(mix_b)
    if b - a < 8:
        return np.nan
    t = np.arange(a, b)
    u = off_song_minus_mix * FPS + t * rate
    ok = (u >= 0) & (u < len(os_) - 1)
    if ok.sum() < 8:
        return np.nan
    x = om[t[ok]]
    y = np.interp(u[ok], np.arange(len(os_)), os_)
    if x.std() < 1e-9 or y.std() < 1e-9:
        return np.nan
    return float(np.corrcoef(x, y)[0, 1])
