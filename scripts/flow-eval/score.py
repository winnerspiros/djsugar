# Scores every transition of a flow_set harness run (crates/app/src/state/flow_set.rs).
# usage: python -I scripts/flow-eval/score.py <run dir> <vocals dir or -> <judge.onnx or -> <out.md> [snippets dir]
# run dir: master.wav, decks.wav, timeline.jsonl, songs.jsonl, plans.jsonl. vocals dir: <song stem>.wav vocal stems
# (demucs), for vocal clash. Writes a markdown scorecard and scorecard.json beside it, and 30 s MP3 snippets.
import json, math, os, pathlib, subprocess, sys, wave
import numpy as np

PASS = dict(cut_ms=30.0, beat_ms=20.0, played=0.60, hole_db=3.0, peak_db=3.0, clash_s=2.0)


def wav(p):
    with wave.open(str(p)) as w:
        n, c, r = w.getnframes(), w.getnchannels(), w.getframerate()
        x = np.frombuffer(w.readframes(n), "<i2").astype(np.float32) / 32767
    return x.reshape(-1, c), r


def jl(p):
    out = []
    for l in open(p):
        try:
            out.append(json.loads(l))
        except ValueError:
            pass
    return out


def db(x):
    return 10 * np.log10(np.maximum(x, 1e-10))


def rms_track(x, r, hop=0.1, win=0.4):
    h, n = int(hop * r), int(win * r)
    k = max(0, (len(x) - n) // h)
    e = np.array([np.mean(x[i * h:i * h + n] ** 2) for i in range(k)])
    return db(e), hop


def onset_time(x, r, t0, floor=-45.0):
    """First 5 ms frame from t0 - 0.1 s on whose 20 ms level is over `floor` dB, in s (t0 when none is)."""
    h, n = int(r * 0.005), int(r * 0.02)
    s = max(0, int((t0 - 0.1) * r))
    seg = x[s:s + int(0.8 * r)]
    k = max(0, (len(seg) - n) // h)
    for i in range(k):
        if db(np.mean(seg[i * h:i * h + n] ** 2)) > floor:
            return (s + i * h + n / 2) / r
    return t0


def onset(x, r):
    # band-limited (>150 Hz and kick 40-120 Hz) log-energy flux at ~5.8 ms
    hop, n = int(r * 0.0058), 1024
    k = max(0, (len(x) - n) // hop)
    if k < 10:
        return np.zeros(1), hop / r
    F = x[np.arange(k)[:, None] * hop + np.arange(n)[None]] * np.hanning(n)
    P = np.abs(np.fft.rfft(F, axis=1)) ** 2
    f = np.fft.rfftfreq(n, 1 / r)
    lo = db(P[:, (f > 40) & (f < 130)].sum(1))
    hi = db(P[:, f > 150].sum(1))
    o = np.maximum(np.diff(lo, prepend=lo[0]), 0) + 0.5 * np.maximum(np.diff(hi, prepend=hi[0]), 0)
    return o, hop / r


def beat_error(a, b, r, beat):
    """Median lag (s) of B's onsets against A's in 4 s windows, within half a beat, and how sure."""
    oa, h = onset(a, r)
    ob, _ = onset(b, r)
    L = int(beat / 2 / h)
    W = int(4.0 / h)
    lags, zs = [], []
    for s in range(L, len(oa) - W - L, W // 2):
        x = oa[s:s + W] - oa[s:s + W].mean()
        y = ob[s - L:s + W + L]
        xc = np.array([np.dot(x, y[L + l:L + l + W] - y[L + l:L + l + W].mean()) for l in range(-L, L + 1)])
        if not np.any(xc):
            continue
        z = (xc.max() - xc.mean()) / (xc.std() + 1e-9)
        lags.append((int(np.argmax(xc)) - L) * h)
        zs.append(z)
    if not lags:
        return None, 0.0, None
    lags, zs = np.array(lags), np.array(zs)
    good = zs > 2.5
    if good.sum() == 0:
        return None, float(zs.max()), None
    l = lags[good]
    return float(np.median(np.abs(l))), float(np.median(zs[good])), float(l.max() - l.min())


# the judge's input (as the judge was trained): 30 s mono at 11025 Hz, 64 log-mels pooled by 4, 4-band onset flux
JSR, NFFT, JHOP, POOL, NMEL, FHOP, FFT2 = 11025, 2048, 512, 4, 64, 128, 512
FBANDS = [(30, 150), (150, 600), (600, 2500), (2500, 5500)]


def frames(x, n, h):
    k = 1 + (len(x) - n) // h
    return x[np.arange(k)[:, None] * h + np.arange(n)[None]]


def melbank():
    f = np.fft.rfftfreq(NFFT, 1 / JSR)
    m = lambda h: 2595 * np.log10(1 + h / 700)
    im = lambda x: 700 * (10 ** (x / 2595) - 1)
    pts = im(np.linspace(m(30), m(5400), NMEL + 2))
    M = np.zeros((NMEL, len(f)), np.float32)
    for i in range(NMEL):
        a, c, b = pts[i:i + 3]
        M[i] = np.clip(np.minimum((f - a) / (c - a), (b - f) / (b - c)), 0, None)
    return M


def judge_feats(y):
    H = int(30 * JSR)
    y = np.pad(y[:H], (0, max(0, H - len(y)))).astype(np.float32)
    P = np.abs(np.fft.rfft(frames(y, NFFT, JHOP) * np.hanning(NFFT).astype(np.float32), axis=1)) ** 2
    L = 10 * np.log10(P @ melbank().T + 1e-8)
    L = L[: (len(L) // POOL) * POOL].reshape(-1, POOL, NMEL).mean(1)
    mel = (L - L.mean()).T
    P = np.abs(np.fft.rfft(frames(y, FFT2, FHOP) * np.hanning(FFT2).astype(np.float32), axis=1)) ** 2
    f = np.fft.rfftfreq(FFT2, 1 / JSR)
    E = np.stack([10 * np.log10(P[:, (f >= a) & (f < b)].sum(1) + 1e-8) for a, b in FBANDS])
    return mel.astype(np.float16), np.maximum(np.diff(E, axis=1, prepend=E[:, :1]), 0).astype(np.float16)


CAMELOT = {}
for t in range(12):
    CAMELOT[(t, False)] = ((t * 7) % 12 + 8 - 1) % 12 + 1
    CAMELOT[(t, True)] = ((t * 7) % 12 + 5 - 1) % 12 + 1


def key_dist(a, b):
    if not a or not b:
        return None
    ca, cb = CAMELOT[(a["tonic"], a["minor"])], CAMELOT[(b["tonic"], b["minor"])]
    d = min((ca - cb) % 12, (cb - ca) % 12)
    return d + (0 if a["minor"] == b["minor"] else 1)


def tempo_gap(a, b):
    if not a or not b:
        return None
    return min(abs(b * m / a - 1) for m in (1, 2, 0.5)) * 100


def main():
    run = pathlib.Path(sys.argv[1]); vdir = sys.argv[2]; judge = sys.argv[3]; out = pathlib.Path(sys.argv[4])
    snips = pathlib.Path(sys.argv[5]) if len(sys.argv) > 5 else None
    m, r = wav(run / "master.wav"); dk, _ = wav(run / "decks.wav")
    tl = jl(run / "timeline.jsonl"); songs = jl(run / "songs.jsonl"); plans = jl(run / "plans.jsonl")
    T = np.array([s["t"] for s in tl])
    mono = m.mean(1)
    lvl, hop = rms_track(mono, r)
    dl = [rms_track(dk[:, d], r)[0] for d in range(dk.shape[1])]

    def song_of(deck, load):
        c = [s for s in songs if s["deck"] == deck and s["load"] == load]
        return c[-1] if c else None

    def at(t):
        return tl[min(len(tl) - 1, int(np.searchsorted(T, t)))]

    # every load of a deck: the time it sounded and the song seconds it covered
    loads = {}
    for s in tl:
        for d in range(len(s["load"])):
            key = (d, s["load"][d])
            i = int(s["t"] / hop)
            if s["play"][d] and i < len(dl[d]) and dl[d][i] > -45:
                a = loads.setdefault(key, [s["t"], s["t"], s["pos"][d], s["pos"][d]])
                a[1] = s["t"]; a[2] = min(a[2], s["pos"][d]); a[3] = max(a[3], s["pos"][d])
    order = sorted(loads.items(), key=lambda kv: kv[1][0])

    vocal = {}

    def vocals(path):
        if path in vocal:
            return vocal[path]
        v = None
        p = pathlib.Path(vdir) / (pathlib.Path(path).stem + ".wav") if vdir != "-" else None
        if p and p.exists():
            x, vr = wav(p)
            e, vh = rms_track(x.mean(1), vr, 0.1, 0.4)
            floor = max(-42.0, np.percentile(e, 90) - 14)
            v = (e > floor, vh)
        vocal[path] = v
        return v

    def sung(path, pos):
        v = vocals(path)
        if v is None:
            return None
        a, h = v; i = int(pos / h)
        return bool(a[i]) if 0 <= i < len(a) else False

    starts = [p for p in plans if p.get("event") == "start"]
    ends = [p for p in plans if p.get("event") == "end"]
    rows = []
    sess = None
    if judge != "-":
        import onnxruntime as ort
        sess = ort.InferenceSession(judge)
    # the songs in the order heard, each deck change a transition, planned or not
    for n in range(1, len(order)):
        (da, la), A = order[n - 1]; (db_, lb), B = order[n]
        sa, sb = song_of(da, la), song_of(db_, lb)
        st = next((p for p in starts if p["to"] == db_ and abs(p["t"] - B[0]) < 90 and p["t"] <= B[0] + 2), None)
        en = next((e for e in ends if st and e["t"] >= st["t"]), None)
        t0 = min(st["t"] if st else B[0], B[0])
        # the seam's end: A last heard (a plan can run on after it, its lanes holding B)
        t1 = max(t0 + 1.0, A[1])
        row = dict(n=n, a=sa and sa["title"], b=sb and sb["title"], planned=bool(st))
        row["technique"] = st["kind"] if st else "none (no Flow mix)"
        row["describe"] = st["describe"] if st else ""
        row["bars"] = st["bars"] if st else None
        durA = sa["seconds"] if sa else None; durB = sb["seconds"] if sb else None
        row["a_out"] = A[3] / durA if durA else None
        row["a_mix_at"] = (at(t0)["pos"][da] / durA) if durA else None
        row["b_in"] = B[2] / durB if durB else None
        row["a_played"] = (A[3] - A[2]) / durA if durA else None
        row["a_played_s"] = A[3] - A[2]
        row["tempo_gap_pct"] = tempo_gap(sa and sa["bpm"], sb and sb["bpm"])
        row["key_dist"] = key_dist(sa and sa["key"], sb and sb["key"])
        row["bpm"] = [sa and sa["bpm"], sb and sb["bpm"]]
        # overlap: both decks within 12 dB of their own loudest in the window
        i0, i1 = int(max(0, t0 - 4) / hop), int((t1 + 4) / hop)
        ea, eb = dl[da][i0:i1], dl[db_][i0:i1]
        both = (ea > -30) & (eb > -30) & (np.abs(ea - eb) < 15)
        ov = np.where(both)[0]
        row["overlap_s"] = float(len(ov) * hop)
        beat = 60 / (sa["bpm"] or 120) if sa and sa["bpm"] else 0.5
        beat_matched = st is not None and row["overlap_s"] >= 4 and (row["tempo_gap_pct"] or 99) < 8
        row["beat_ms"] = row["beat_z"] = row["drift_ms"] = None
        if len(ov) and row["overlap_s"] >= 4:
            s0, s1 = int((i0 + ov[0]) * hop * r), int((i0 + ov[-1]) * hop * r)
            e, z, spread = beat_error(dk[s0:s1, da], dk[s0:s1, db_], r, beat)
            row["beat_ms"] = None if e is None else e * 1000
            row["beat_z"] = z; row["drift_ms"] = None if spread is None else spread * 1000
        row["beat_matched"] = beat_matched
        # hard cut (no real overlap): B's first beat must land on A's beat grid. At B's first sounding sample, the
        # wall time to A's next grid beat and to B's next grid beat should agree (wrapped to half of A's beat).
        row["cut_ms"] = None
        row["hard_cut"] = row["overlap_s"] < 2
        if row["hard_cut"] and sa and sb and sa.get("bpm") and sb.get("bpm") and sa.get("first_beat") is not None \
                and sb.get("first_beat") is not None:
            # B's onset to 5 ms: the 0.4 s level windows start up to 0.4 s before the sound does
            t_on = onset_time(dk[:, db_], r, B[0])
            s_in = at(t_on); ba, bb = 60 / sa["bpm"], 60 / sb["bpm"]
            # A is gone at a cut, so carry its grid on from its last heard position
            # (each position moved on from its timeline line's own time to the onset's)
            s_a = at(A[1])
            pa = s_a["pos"][da] + (t_on - s_a["t"])
            pb = s_in["pos"][db_] + (t_on - s_in["t"])
            # first_beat is in the song's frames; B's first heard beat is its grid beat nearest the onset
            na = (-(pa - sa["first_beat"] / sa["rate"])) % ba
            nb = (-(pb - sb["first_beat"] / sb["rate"])) % bb
            nb = nb - bb if nb > bb / 2 else nb
            e = (na - nb + ba / 2) % ba - ba / 2
            row["cut_ms"] = abs(e) * 1000
        # loudness: 2 s smoothed master level in the mix against the songs on either side
        sm = np.convolve(lvl, np.ones(20) / 20, mode="same")
        pre = sm[int(max(0, t0 - 25) / hop):int(max(1, t0 - 3) / hop)]
        post = sm[int((t1 + 3) / hop):int((t1 + 25) / hop)]
        mid = sm[int(t0 / hop):max(int(t0 / hop) + 1, int(t1 / hop))]
        base = [np.median(x) for x in (pre, post) if len(x)]
        if base and len(mid):
            ref = min(base)
            row["hole_db"] = float(ref - mid.min())
            row["peak_db"] = float(mid.max() - max(base))
        else:
            row["hole_db"] = row["peak_db"] = None
        w = mono[int(max(0, t0 - 2) * r):int((t1 + 2) * r)]
        row["clipped"] = int(np.sum(np.abs(w) >= 0.999))
        row["true_peak"] = float(20 * np.log10(max(1e-9, np.abs(w).max()))) if len(w) else None
        # vocal clash: both songs singing where both are heard
        clash = 0.0; known = True
        for k in ov:
            t = (i0 + k) * hop
            s = at(t)
            va = sung(sa["path"], s["pos"][da]) if sa else None
            vb = sung(sb["path"], s["pos"][db_]) if sb else None
            if va is None or vb is None:
                known = False; break
            if va and vb:
                clash += hop
        row["clash_s"] = clash if known else None
        row["double_vocal"] = st["double_vocal"] if st else False
        # judge on 30 s around the mix's middle
        mid_t = (t0 + t1) / 2 if t1 - t0 < 20 else t1 - 8
        row["judge"] = None
        if sess is not None:
            from scipy.signal import resample_poly
            c0 = int(max(0, mid_t - 15) * r)
            y = resample_poly(mono[c0:c0 + 30 * r], JSR, r)
            M, F = judge_feats(y)
            s_ = sess.run(None, {"mel": M[None].astype(np.float32), "flux": F[None].astype(np.float32)})[0]
            row["judge"] = float(np.ravel(s_)[0])
        row["t"] = [t0, t1]
        if snips:
            snips.mkdir(parents=True, exist_ok=True)
            name = f"t{n:02d}.mp3"
            subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-ss", f"{max(0, mid_t - 15):.2f}", "-t", "30", "-i",
                            str(run / "master.wav"), "-b:a", "160k", str(snips / name)], check=False)
            row["snippet"] = name
        # verdict
        why = []
        if not st:
            why.append("no Flow mix: the song ran out or was cut without a plan")
        if row["cut_ms"] is not None and row["cut_ms"] > PASS["cut_ms"]:
            why.append(f"hard cut lands B {row['cut_ms']:.0f} ms off A's beat grid")
        if beat_matched and row["beat_ms"] is not None and row["beat_ms"] > PASS["beat_ms"]:
            why.append(f"beats {row['beat_ms']:.0f} ms apart in the overlap")
        if beat_matched and row["beat_ms"] is None and row["overlap_s"] >= 8:
            why.append("no common beat found in the overlap (train-wreck or beatless)")
        if row["drift_ms"] is not None and beat_matched and row["drift_ms"] > 40:
            why.append(f"beats drift {row['drift_ms']:.0f} ms over the overlap")
        if row["a_played"] is not None and row["a_played"] < PASS["played"]:
            why.append(f"A played only {row['a_played'] * 100:.0f}% ({row['a_played_s']:.0f} s)")
        if row["hole_db"] is not None and row["hole_db"] > PASS["hole_db"]:
            why.append(f"loudness hole {row['hole_db']:.1f} dB")
        if row["peak_db"] is not None and row["peak_db"] > PASS["peak_db"]:
            why.append(f"loudness bump +{row['peak_db']:.1f} dB")
        if row["clipped"] > 0:
            why.append(f"{row['clipped']} clipped samples")
        if row["clash_s"] is not None and row["clash_s"] > PASS["clash_s"] and not row["double_vocal"]:
            why.append(f"vocals clash {row['clash_s']:.1f} s")
        if row["tempo_gap_pct"] is not None and row["tempo_gap_pct"] > 8 and row["overlap_s"] > 8:
            why.append(f"long overlap ({row['overlap_s']:.0f} s) across a {row['tempo_gap_pct']:.0f}% tempo gap")
        row["fail"] = why
        rows.append(row)
    # the last song
    if order:
        (d, l), Z = order[-1]; sz = song_of(d, l)
        last = dict(title=sz and sz["title"], played=(Z[3] - Z[2]) / sz["seconds"] if sz else None)
    else:
        last = None
    json.dump(dict(rows=rows, last=last, pass_=PASS, songs_heard=len(order)), open(out.with_suffix(".json"), "w"), indent=1)
    f = lambda v, p=0: "–" if v is None else (f"{v:.{p}f}" if isinstance(v, float) else str(v))
    lines = [f"# Flow set scorecard: {run.name}", "",
             f"{len(order)} songs heard, {len(rows)} transitions, {sum(1 for x in rows if not x['fail'])} pass. "
             f"Pass: hard cuts land B within {PASS['cut_ms']:.0f} ms of A's grid beat, beat error < {PASS['beat_ms']:.0f} ms where beat-matched, song played ≥ {PASS['played'] * 100:.0f}%, "
             f"no loudness hole/bump > 3 dB, no clipping, no vocal clash > {PASS['clash_s']:.0f} s.", "",
             "| # | A -> B | technique | bars | A mix at / out | B in | A played | tempo Δ% | key Δ | overlap s | beat ms (z) | cut ms | hole/bump dB | clip | clash s | judge | verdict |",
             "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for x in rows:
        lines.append(
            f"| {x['n']} | {x['a']} -> {x['b']} | {x['technique']} | {f(x['bars'])} | {f(x['a_mix_at'], 2)} / {f(x['a_out'], 2)} | "
            f"{f(x['b_in'], 2)} | {f(x['a_played'], 2)} | {f(x['tempo_gap_pct'], 1)} | {f(x['key_dist'])} | {f(x['overlap_s'], 0)} | "
            f"{f(x['beat_ms'], 0)} ({f(x['beat_z'], 1)}) | {f(x['cut_ms'], 0)} | {f(x['hole_db'], 1)}/{f(x['peak_db'], 1)} | {x['clipped']} | {f(x['clash_s'], 1)} | "
            f"{f(x['judge'], 2)} | {'PASS' if not x['fail'] else 'FAIL: ' + '; '.join(x['fail'])} |")
    lines += ["", "Plans as Flow described them:", ""]
    lines += [f"{x['n']}. {x['describe'] or x['technique']}" for x in rows]
    out.write_text("\n".join(lines) + "\n")
    print("\n".join(lines))


main()
