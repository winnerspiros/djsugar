#!/usr/bin/env python3
"""DJ action decoder (analysis by synthesis) for Flow set recreation.

Given a mix (its separated stems), the decoded layers (song -> mix time maps) and the songs' own stems, recover
the controls the DJ moved: fader, 3-band EQ / kills, color filter, echo / reverb sends, gater, brake, loops,
rolls, jumps, stem mutes, rate / key. Every action carries a capability id from capabilities.json or is logged
as missing. Effect responses (EQ, filter, echo, reverb) are measured by rendering through DJ Sugar's own engine
(flow_sim), so fitted values map 1:1 to the app's controls.

  act.py templates FLOW_SIM WORKDIR OUT.json         measure engine EQ/filter responses per band
  act.py synth FLOW_SIM STEMDIR OUTDIR SEED [SAMPLEDIR...]  synthetic mix with known actions (engine-rendered)
  act.py decode CONFIG.json OUT.json                 decode actions
  act.py eval GT.json DETECTED.json                  recall / precision per action type
  act.py rebuild CONFIG.json ACTIONS.json OUTDIR     scores with / without actions for flow_sim
"""
import json
import math
import os
import subprocess
import sys

import numpy as np
import soundfile as sf

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import detect2 as D2  # noqa: E402
from scipy.optimize import nnls
from scipy.signal import resample_poly

SR = 22050
HOP = 512
NF = 2048
FPS = SR / HOP
STEMS = ["vocals", "drums", "bass", "other"]
EDGES = [20, 60, 120, 200, 300, 500, 900, 1600, 3000, 5000, 8000, 11025]
NB = len(EDGES) - 1
GROUP = np.array([0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2])  # engine EQ bands low < 300 Hz < mid < 3 kHz < high
EQ_STEPS = [0.0, -3.0, -6.0, -9.0, -12.0, -18.0, -26.0]
F_STEPS = np.round(np.arange(-1.0, 1.0001, 0.1), 2)
KILL_DB = -20.0

_freqs = np.linspace(0, SR / 2, NF // 2 + 1)
_bandsel = [(_freqs >= EDGES[i]) & (_freqs < EDGES[i + 1]) for i in range(NB)]


# ---------------------------------------------------------------- audio
def load(path, t0=0.0, dur=None):
    info = sf.info(path)
    start = int(t0 * info.samplerate)
    stop = None if dur is None else start + int(dur * info.samplerate)
    y, sr = sf.read(path, start=max(start, 0), stop=stop, dtype="float32", always_2d=True)
    y = y.mean(1)
    if sr != SR:
        g = math.gcd(sr, SR)
        y = resample_poly(y, SR // g, sr // g).astype(np.float32)
    return y


def audio(d, name):
    """d/name.wav or d/name.flac, whichever exists (None if neither)."""
    for ext in (".wav", ".flac"):
        if os.path.exists(os.path.join(d, name + ext)):
            return os.path.join(d, name + ext)
    return None


def bandpow(y):
    """(NB, frames) band power."""
    n = 1 + max(0, (len(y) - NF)) // HOP
    if len(y) < NF:
        y = np.pad(y, (0, NF - len(y)))
        n = 1
    idx = np.arange(NF)[None, :] + HOP * np.arange(n)[:, None]
    w = np.hanning(NF).astype(np.float32)
    out = np.zeros((NB, n), np.float32)
    for a in range(0, n, 2048):
        X = np.abs(np.fft.rfft(y[idx[a:a + 2048]] * w, axis=1)) ** 2
        for b in range(NB):
            out[b, a:a + 2048] = X[:, _bandsel[b]].sum(1)
    return out


def db(x):
    return 10 * np.log10(np.maximum(x, 1e-12))


# ---------------------------------------------------------------- capabilities
# Action type -> the capability ids (flow-train/data/recreate/capabilities.json) that replay it, best first.
TYPE_CAPS = {
    "play/load": ["cmd.Play", "cmd.Load"],
    "fader": ["cmd.Volume", "cmd.Gain"],
    "eq": ["cmd.Eq"],
    "eq_kill": ["cmd.Kill", "cmd.Eq"],
    "filter": ["cmd.Filter", "fx.filter"],
    "filter_sweep": ["cmd.Filter", "fx.filter"],
    "echo": ["fx.echo", "cmd.Echo", "fx.echo_out"],
    "reverb": ["fx.reverb", "fx.hall"],
    "gate": ["fx.gate"],
    "loop": ["cmd.Loop"],
    "loop_roll": ["cmd.LoopRoll", "fx.roll"],
    "beatjump": ["cmd.BeatJump"],
    "hotcue_jump": ["cmd.HotCue", "cmd.Seek"],
    "stem_mute": ["cmd.Stem", "cmd.StemLevel"],
    "rate": ["cmd.Rate"],
    "key": ["cmd.Key"],
    "brake": ["cmd.Brake", "fx.brake", "fx.tape_stop"],
    "backspin": ["cmd.Spin", "fx.backspin", "scratch.backspin"],
    "scratch": ["cmd.Scratch", "scratch.baby", "flow.Kind.Scratch"],
    "flanger": ["fx.flanger", "station.Flanger"],
    "phaser": ["fx.phaser", "station.Phaser"],
    "sample": ["sampler.builtin", "ctl.sampler.cue_gotoandplay.L653"],
    "crossfader": ["cmd.Crossfader", "ctl.controls.crossfader.L1038", "scratch.transformer"],
    "unexplained_burst": [],
}
# What the decoder has a detector for (everything else in capabilities.json is listed as not yet detectable).
DETECTED_CAPS = sorted({c for v in TYPE_CAPS.values() for c in v})


class Caps:
    """Candidate action set from capabilities.json; the grepped interim list is the fallback."""

    def __init__(self, path):
        self.ids, self.source, self.all = set(), "none", []
        if path and os.path.exists(path):
            d = json.load(open(path))
            caps = d.get("capabilities", []) if isinstance(d, dict) else d
            self.source = os.path.basename(path) + (f" ({d.get('source')})" if isinstance(d, dict) else "")
            self.all = caps
            self.ids = {c.get("id") for c in caps if c.get("id")}

    def resolve(self, typ):
        """The capability id replaying this action type, else None (the action is then logged as missing)."""
        return next((c for c in TYPE_CAPS.get(typ, []) if c in self.ids), None)

    def coverage(self):
        """Every capability, and whether the decoder can detect it from audio yet."""
        out = {}
        for c in self.all:
            g = c.get("group", "?")
            out.setdefault(g, {"detected": [], "no_detector": []})
            out[g]["detected" if c["id"] in DETECTED_CAPS else "no_detector"].append(c["id"])
        return out


# ---------------------------------------------------------------- layers / time maps
def norm_layers(score, t0):
    """Layers as [{song, slug, stem, file_dir, segs:[(song_t0, mix_t0, dur, rate)], pitch, bpm}] in window time."""
    import ast

    out = []
    for i, l in enumerate(score["layers"]):
        song = l.get("song")
        if isinstance(song, str) and song.startswith("{"):
            song = ast.literal_eval(song)
        segs = l.get("segments")
        if isinstance(segs, str):
            segs = ast.literal_eval(segs)
        rate = float(l.get("rate") or 1.0) if not isinstance(l.get("rate"), str) or l["rate"] != "None" else 1.0
        S = []
        for s in segs:
            if isinstance(s, dict):
                d = s["mix_end"] - s["mix_start"]
                r = (s["song_end"] - s["song_start"]) / d if d > 0 else rate
                S.append((s["song_start"], s["mix_start"] - t0, d, r))
            else:
                S.append((s[0], s[1] - t0, s[2], s[3]))
        played = l.get("played")
        if isinstance(played, str) and played.startswith("{"):
            played = ast.literal_eval(played)
        bpm = (played or {}).get("bpm") if isinstance(played, dict) else None
        slug = song["slug"] if isinstance(song, dict) else (l.get("slug") or os.path.basename(l["file"]).split(".")[0])
        name = f"{song['artist']} - {song['title']}" if isinstance(song, dict) else str(song)
        ps = l.get("pitch_shift_st", l.get("pitch", 0.0))
        out.append({"i": i, "id": l.get("id", f"L{i:02d}"), "song": name, "slug": slug, "stem": l["stem"],
                    "segs": merge_segs(S), "pitch": float(ps) if ps not in (None, "None") else 0.0,
                    "bpm": bpm, "file": l.get("file")})
    return out


def merge_segs(S):
    """Overlapping decode blocks with the same song offset become one segment; offset changes stay jumps."""
    S = sorted(S, key=lambda s: s[1])
    out = []
    for s in S:
        if out:
            p = out[-1]
            off_p = p[0] - p[3] * p[1]
            off_s = s[0] - s[3] * s[1]
            if abs(off_p - off_s) < 0.15 and s[1] <= p[1] + p[2] + 0.5 and abs(p[3] - s[3]) < 0.02:
                end = max(p[1] + p[2], s[1] + s[2])
                out[-1] = (p[0], p[1], end - p[1], p[3])
                continue
            if s[1] < p[1] + p[2]:  # overlapping different offset: the new block takes over at its start
                out[-1] = (p[0], p[1], max(0.0, s[1] - p[1]), p[3])
        out.append(tuple(s))
    return [s for s in out if s[2] > 0.05]


def song_map(layers):
    """slug -> stem -> segs, plus slug -> union segs (any stem) for stems the score does not list."""
    m = {}
    for l in layers:
        m.setdefault(l["slug"], {}).setdefault(l["stem"], []).extend(l["segs"])
    for slug, d in m.items():
        allseg = sorted([s for v in d.values() for s in v], key=lambda s: s[1])
        d["_any"] = merge_segs(allseg)
        for k in list(d):
            d[k] = sorted(d[k], key=lambda s: s[1])
    return m


def render_ref(y, segs, n, src_sr=SR):
    """The song stem placed in mix time by its segments (linear interp, rate as resampling)."""
    out = np.zeros(n, np.float32)
    for song_t0, mix_t0, dur, rate in segs:
        a = int(round(mix_t0 * SR))
        b = min(n, int(round((mix_t0 + dur) * SR)))
        if b <= max(a, 0):
            continue
        tt = np.arange(max(a, 0), b)
        src = song_t0 * src_sr + (tt - a) * rate
        ok = (src >= 0) & (src < len(y) - 1)
        out[tt[ok]] = np.interp(src[ok], np.arange(len(y)), y)
    return out


# ---------------------------------------------------------------- templates (engine responses)
def fallback_templates():
    """Analytic stand-in, used only until engine-measured templates exist."""
    fc = np.sqrt(np.array(EDGES[:-1]) * np.array(EDGES[1:]))
    T = {"eq": {}, "filter": {}}
    for g, (lo, hi) in enumerate([(0, 300), (300, 3000), (3000, 20000)]):
        for e in EQ_STEPS:
            w = np.array([1.0 if lo <= f < hi else 0.15 for f in fc])
            T["eq"][f"{g}:{e}"] = list(e * w)
    for v in F_STEPS:
        if v == 0:
            T["filter"][str(v)] = [0.0] * NB
            continue
        if v < 0:
            c = 20000 * (20 / 20000) ** (abs(v) ** 0.7)
            r = -12 * np.log2(np.maximum(fc / c, 1))
        else:
            c = 20 * (20000 / 20) ** (v ** 0.7)
            r = -12 * np.log2(np.maximum(c / fc, 1))
        T["filter"][str(v)] = list(np.maximum(r, -60))
    T["source"] = "analytic fallback"
    return T


def measure_templates(flow_sim, work, out):
    """Render white noise through the engine's EQ and color filter at each fitted value, band response in dB."""
    os.makedirs(work, exist_ok=True)
    rng = np.random.default_rng(1)
    noise = (0.1 * rng.standard_normal(44100 * 2 * 60)).astype(np.float32).reshape(-1, 2)
    nf = os.path.abspath(os.path.join(work, "noise.wav"))
    sf.write(nf, noise, 44100)
    plans = {"dry": []}
    for g, name in enumerate(["eq_low", "eq_mid", "eq_high"]):
        plans[name] = [(e, g) for e in EQ_STEPS]
    plans["filter"] = [(float(v), None) for v in F_STEPS]
    resp = {}
    for name, steps in plans.items():
        seg_len = 2.0
        n = max(1, len(steps))
        curve = []
        for k, (v, _) in enumerate(steps):
            curve += [[k * seg_len + 0.01, v], [k * seg_len + seg_len - 0.01, v]]
        lay = {"file": nf, "stem": "full", "segments": [[0.0, 0.0, n * seg_len, 1.0]], "curves": {}}
        if name != "dry":
            lay["curves"][name] = curve
        sc = {"rate": 44100, "seconds": n * seg_len, "layers": [lay]}
        sp = os.path.join(work, f"t_{name}.json")
        json.dump(sc, open(sp, "w"))
        wav = os.path.join(work, f"t_{name}.wav")
        subprocess.run([flow_sim, "score", "--score", sp, "--out", wav], check=True, capture_output=True)
        y = load(wav)
        P = bandpow(y)
        resp[name] = []
        for k in range(n):
            a, b = int((k * seg_len + 0.5) * FPS), int((k * seg_len + seg_len - 0.2) * FPS)
            resp[name].append(db(P[:, a:b].mean(1)))
    dry = resp["dry"][0]
    T = {"eq": {}, "filter": {}, "source": "engine-measured (flow_sim noise renders)"}
    for g, name in enumerate(["eq_low", "eq_mid", "eq_high"]):
        for e, r in zip(EQ_STEPS, resp[name]):
            T["eq"][f"{g}:{e}"] = [float(x) for x in np.round(r - dry, 2)]
    for v, r in zip(F_STEPS, resp["filter"]):
        T["filter"][str(float(v))] = [float(x) for x in np.round(np.maximum(r - dry, -60), 2)]
    # reverb decay -> RT60: a noise burst through fx.reverb at each Decay, the tail's slope
    burst = np.zeros((44100 * 6, 2), np.float32)
    burst[:22050] = noise[:22050]
    bf = os.path.abspath(os.path.join(work, "burst.wav"))
    sf.write(bf, burst, 44100)
    T["reverb_rt60"] = {}
    for p in (0.0, 0.25, 0.5, 0.75, 1.0):
        lay = {"file": bf, "stem": "full", "segments": [[0.0, 0.0, 6.0, 1.0]],
               "curves": {"reverb": [[0.0, 1.0]], "reverb_decay": [[0.0, p]]}}
        sp = os.path.join(work, f"t_rev{p}.json")
        json.dump({"rate": 44100, "seconds": 6.0, "layers": [lay]}, open(sp, "w"))
        wav = sp[:-5] + ".wav"
        r = subprocess.run([flow_sim, "score", "--score", sp, "--out", wav], capture_output=True)
        if r.returncode:
            continue
        e = db(bandpow(load(wav)).sum(0) + 1e-12)
        a = int(0.62 * FPS)
        tail = e[a:]
        stop = np.flatnonzero(tail < tail[0] - 40)
        tail = tail[:stop[0] if len(stop) else len(tail)]
        if len(tail) > 4:
            slope = float(np.polyfit(np.arange(len(tail)) / FPS, tail, 1)[0])
            T["reverb_rt60"][str(p)] = round(60 / max(-slope, 1e-3), 2)
    json.dump(T, open(out, "w"), indent=1)
    print("templates ->", out)


def template_bank(T):
    """All (eq_low, eq_mid, eq_high, filter) combos as rows of band dB, with their sparsity cost."""
    eqs = {g: [np.array(T["eq"][f"{g}:{e}"]) for e in EQ_STEPS] for g in range(3)}
    fil = [np.array(T["filter"][str(float(v))]) for v in F_STEPS]
    rows, params, cost = [], [], []
    for i0 in range(len(EQ_STEPS)):
        for i1 in range(len(EQ_STEPS)):
            for i2 in range(len(EQ_STEPS)):
                base = eqs[0][i0] + eqs[1][i1] + eqs[2][i2]
                for j, f in enumerate(fil):
                    rows.append(base + f)
                    params.append((EQ_STEPS[i0], EQ_STEPS[i1], EQ_STEPS[i2], float(F_STEPS[j])))
                    cost.append((i0 > 0) + (i1 > 0) + (i2 > 0) + 1.5 * (F_STEPS[j] != 0))
    return np.array(rows, np.float32), params, np.array(cost, np.float32)


def tail_render(fsim, cfg, sm_, slug, k, t_end, amt, typ, beat_s, state=None):
    """4 s of the stem up to t_end then 3 s of tail, through flow_sim with an echo or reverb send from 1 beat before."""
    segs = sm_.get(k) or sm_["_any"]
    seg = next((x for x in segs if x[1] <= t_end - 0.02 < x[1] + x[2]), None)
    if seg is None:
        return None
    pos = seg[0] + (t_end - 4.0 - seg[1]) * seg[3]
    if pos < 0:
        return None
    f = audio(os.path.join(cfg["orig_stems"], slug), k)
    lay = {"file": os.path.abspath(f), "stem": "full", "segments": [[pos, 0.0, 4.0, seg[3]]], "curves": {}}
    if typ in ("echo", "reverb") and amt > 0:
        lay["curves"][typ] = [[4.0 - 2 * beat_s - 0.01, 0.0], [4.0 - 2 * beat_s, amt]]
    for name, v in (state or {}).items():
        if v:
            lay["curves"][name] = [[0.0, float(v)]]
    work = cfg.get("work", "work")
    os.makedirs(work, exist_ok=True)
    sp = os.path.join(work, f"tail_{os.getpid()}.json")
    wav = sp[:-5] + ".wav"
    json.dump({"rate": 44100, "seconds": 7.0, "layers": [lay]}, open(sp, "w"))
    r = subprocess.run([fsim, "score", "--score", sp, "--out", wav], capture_output=True)
    return load(wav) if r.returncode == 0 else None


def reverb_param(T, rt60):
    """fx.reverb Decay (0-1) for a measured RT60, from the engine-measured table (templates), else a guess."""
    tab = T.get("reverb_rt60") if isinstance(T, dict) else None
    if tab:
        ps = sorted((float(p), v) for p, v in tab.items() if v)
        if ps:
            x = [v for _, v in ps]
            y = [p for p, _ in ps]
            o = np.argsort(x)
            return float(np.interp(rt60, np.array(x)[o], np.array(y)[o]))
    return float(np.clip((rt60 - 0.5) / 4.0, 0.0, 1.0))


def stretch_render(fsim, cfg, sm_, slug, k, ta, tb, curves):
    """The stem as the layer plays it over mix seconds ta..tb, through flow_sim with constant curves (an effect
    on throughout), over the one segment that covers most of it (None under a second)."""
    segs = sm_.get(k) or sm_["_any"]
    seg = max(segs, key=lambda x: min(tb, x[1] + x[2]) - max(ta, x[1]), default=None)
    if seg is None or min(tb, seg[1] + seg[2]) - max(ta, seg[1]) < 1.0:
        return None
    ta, tb = max(ta, seg[1]), min(tb, seg[1] + seg[2])
    pos = seg[0] + (ta - seg[1]) * seg[3]
    f = audio(os.path.join(cfg["orig_stems"], slug), k)
    if pos < 0 or not f:
        return None
    lay = {"file": os.path.abspath(f), "stem": "full", "segments": [[pos, 0.0, tb - ta, seg[3]]],
           "curves": {c: [[0.0, float(v)]] for c, v in curves.items()}}
    work = cfg.get("work", "work")
    os.makedirs(work, exist_ok=True)
    sp = os.path.join(work, f"stretch_{os.getpid()}.json")
    wav = sp[:-5] + ".wav"
    json.dump({"rate": 44100, "seconds": tb - ta, "layers": [lay]}, open(sp, "w"))
    r = subprocess.run([fsim, "score", "--score", sp, "--out", wav], capture_output=True)
    return load(wav) if r.returncode == 0 else None


# ---------------------------------------------------------------- beat grid
def beat_grid(drums, n_sec, bpm_hint=None):
    import librosa

    onset = librosa.onset.onset_strength(y=drums, sr=SR, hop_length=HOP)
    tempo, beats = librosa.beat.beat_track(onset_envelope=onset, sr=SR, hop_length=HOP, start_bpm=bpm_hint or 125,
                                           units="time")
    beats = np.asarray(beats, float)
    if len(beats) < 8:
        bp = 60.0 / float(np.atleast_1d(tempo)[0] or 125)
        beats = np.arange(0, n_sec, bp)
    return beats


class Grid:
    def __init__(self, beats):
        self.b = beats
        self.per = float(np.median(np.diff(beats)))

    def beat(self, t):
        return float(np.interp(t, self.b, np.arange(len(self.b)), left=(t - self.b[0]) / self.per,
                               right=len(self.b) - 1 + (t - self.b[-1]) / self.per))

    def time(self, beat):
        return float(np.interp(beat, np.arange(len(self.b)), self.b))

    def cells(self, n_sec, sub=2):
        """Half-beat cell edges in seconds."""
        nb = int(self.beat(n_sec)) + 1
        return np.array([self.time(k / sub) for k in range(0, nb * sub + 1)])


# ---------------------------------------------------------------- decode
def decode(cfg):
    t0 = cfg.get("t0", 0.0)
    dur = cfg.get("dur")
    caps = Caps(cfg.get("capabilities"))
    T = json.load(open(cfg["templates"])) if cfg.get("templates") and os.path.exists(cfg["templates"]) \
        else fallback_templates()
    bank, bparams, bcost = template_bank(T)
    score = json.load(open(cfg["score"]))
    layers = norm_layers(score, cfg.get("score_t0", t0))
    smap = song_map(layers)
    mix = {k: load(audio(cfg["mix_stems"], k), cfg.get("mix_stems_t0", 0.0), dur) for k in STEMS
           if audio(cfg["mix_stems"], k)}
    n = min(len(v) for v in mix.values())
    n_sec = n / SR
    bpms = [l["bpm"] for l in layers if l.get("bpm")]
    grid = Grid(beat_grid(mix.get("drums", sum(mix.values()))[:n], n_sec, float(np.median(bpms)) if bpms else None))
    edges = grid.cells(n_sec)
    fe = np.clip((edges * FPS).astype(int), 0, None)
    MP = {k: bandpow(v[:n]) for k, v in mix.items()}
    nfr = min(v.shape[1] for v in MP.values())
    ncell = len(edges) - 1

    # refs: every song x stem, placed by the stem's own map or the song's union map
    refs, src, LFS, ENVS = {}, {}, {}, {}
    for slug, d in smap.items():
        for k in mix:
            segs = d.get(k) or d["_any"]
            src[(slug, k)] = "own" if d.get(k) else "song-map"
            path = audio(os.path.join(cfg["orig_stems"], slug), k)
            if not path:
                continue
            y = load(path)
            yr = render_ref(y, segs, n)
            refs[(slug, k)] = bandpow(yr)[:, :nfr]
            ENVS[(slug, k)] = D2.fine_env(yr)
            LFS[(slug, k)] = D2.lfspec(y)

    def active(slug, t):
        return any(s[1] <= t < s[1] + s[2] for s in smap[slug]["_any"])

    # per stem, per cell, per band NNLS over songs playing
    G = {}  # (slug, k) -> (NB, ncell) gain dB (nan = unreliable)
    REL = {}  # (slug, k) -> (ncell,) ref level dB
    for k in mix:
        M = MP[k][:, :nfr]
        songs = [s for s in smap if (s, k) in refs]
        for s in songs:
            G[(s, k)] = np.full((NB, ncell), np.nan, np.float32)
            REL[(s, k)] = np.full(ncell, -120.0, np.float32)
        for c in range(ncell):
            a, b = fe[c], max(fe[c] + 1, fe[c + 1])
            if a >= nfr:
                break
            tc = 0.5 * (edges[c] + edges[c + 1])
            on = [s for s in songs if active(s, tc)]
            if not on:
                continue
            for s in on:
                REL[(s, k)][c] = db(refs[(s, k)][:, a:b].sum(0).mean())
            for band in range(NB):
                A = np.stack([refs[(s, k)][band, a:b] for s in on], 1)
                y = M[band, a:b]
                if A.max() <= 0:
                    continue
                sc = A.max()
                g2, _ = nnls(A / sc, y / sc) if len(on) > 1 or True else (None, None)
                for j, s in enumerate(on):
                    if A[:, j].mean() > 1e-4 * max(refs[(s, k)][:, a:b].sum(0).mean(), 1e-12):
                        G[(s, k)][band, c] = db(g2[j] + 1e-9)
    # joint fit per song and cell: one deck level + one EQ/filter setting shared by its stems (they run through
    # the same deck), stem offsets left free only to flag mutes; robust to a muted or badly separated stem
    lam = cfg.get("lambda", 4.0)
    J = {}
    DECKLVL = {}
    DUMP = {}  # cfg["dump"]: per-type detector traces, saved as an npz for probes
    for s in smap:
        ks = [k for k in mix if (s, k) in G]
        if not ks:
            continue
        song_F = np.full(ncell, np.nan)
        eqv = np.zeros((ncell, 3))
        fv = np.zeros(ncell)
        qual = np.full(ncell, np.nan)
        stem_rel = {k: np.full(ncell, np.nan) for k in ks}
        gainmod = {k: np.full((NB, ncell), np.nan, np.float32) for k in ks}
        for c in range(ncell):
            a_, b_ = fe[c], max(fe[c] + 1, fe[c + 1])
            if a_ >= nfr:
                break
            lv = np.array([REL[(s, k)][c] for k in ks])
            if lv.max() < -75:
                continue
            D, W, K = [], [], []
            for i, k in enumerate(ks):
                if lv[i] < lv.max() - 25:
                    continue
                rb = db(refs[(s, k)][:, a_:b_].mean(1))
                w = np.clip((rb - (rb.max() - 35)) / 35, 0, 1) * np.isfinite(G[(s, k)][:, c])
                if w.sum() < 1:
                    continue
                D.append(np.nan_to_num(np.maximum(G[(s, k)][:, c], -60), nan=0.0))
                W.append(w)
                K.append(k)
            if not D:
                continue
            D, W = np.array(D), np.array(W)
            E = D[None, :, :] - bank[:, None, :]                    # combos x stems x bands
            Fk = (E * W).sum(2) / np.maximum(W.sum(1), 1e-6)       # per-stem level for each combo
            alive = Fk > Fk.max(1, keepdims=True) - 15
            Fc = (Fk * alive).sum(1) / alive.sum(1)                # shared deck level: stems not muted
            Sk = np.clip(Fk - Fc[:, None], -60, 6)
            Sk = np.where(Sk > -15, 0.0, Sk)                        # small stem offsets are not mutes: shared level
            R = E - (Fc[:, None] + Sk)[:, :, None]
            err = (W * np.minimum(R ** 2, 15.0 ** 2)).sum((1, 2)) / W.sum()
            j = int(np.argmin(err + lam * bcost))
            song_F[c] = Fc[j]
            eqv[c] = bparams[j][:3]
            fv[c] = bparams[j][3]
            qual[c] = float(np.sqrt(err[j]))
            for i, k in enumerate(K):
                stem_rel[k][c] = Fk[j, i] - Fc[j]
            for k in ks:
                off = stem_rel[k][c] if np.isfinite(stem_rel[k][c]) and stem_rel[k][c] < -15 else 0.0
                gainmod[k][:, c] = Fc[j] + off + bank[j]
        J[s] = (ks, song_F, eqv, fv, qual, stem_rel, gainmod)
    # the whole mix as explained: every song stem through its fitted deck (band power, frame resolution)
    cell_of = np.clip(np.searchsorted(edges, np.arange(nfr) / FPS, side="right") - 1, 0, ncell - 1)
    EXPL = {k: np.zeros((NB, nfr), np.float32) for k in mix}
    for s, (ks, song_F, eqv, fv, qual, stem_rel, gainmod) in J.items():
        for k in ks:
            g = np.nan_to_num(gainmod[k], nan=-120.0)[:, cell_of]
            EXPL[k] += refs[(s, k)] * 10 ** (g / 10)
    # the same in log-frequency power (24 bins an octave) for the v2 detectors: mix, explained, residual
    LFM = {k: D2.lfspec(mix[k][:n])[:, :nfr] for k in mix}
    band_of_lf = np.clip(np.searchsorted(EDGES, D2.LF_HZ) - 1, 0, NB - 1)
    LFP = {}  # (slug, k) -> the song stem placed in mix time, through its fitted deck
    LFE = {k: np.zeros_like(v) for k, v in LFM.items()}
    for s, (ks, song_F, eqv, fv, qual, stem_rel, gainmod) in J.items():
        for k in ks:
            if (s, k) not in LFS:
                continue
            g = np.nan_to_num(gainmod[k], nan=-120.0)[:, cell_of][band_of_lf]
            P = D2.place(LFS[(s, k)], smap[s].get(k) or smap[s]["_any"], nfr)
            LFP[(s, k)] = P
            LFE[k] += P * 10 ** (g / 10)
    LFR = {k: np.maximum(LFM[k] - LFE[k], 0) for k in mix}
    MENV = {k: D2.fine_env(mix[k][:n]) for k in mix}

    def deck_gain(s, k):
        """Fine-frame broadband gain of song s's stem k through its fitted deck (coarse cells, interpolated)."""
        g = np.nan_to_num(J[s][6][k], nan=-120.0)[:, cell_of]
        r = refs[(s, k)]
        gl = (r * 10 ** (g / 10)).sum(0) / np.maximum(r.sum(0), 1e-12)
        return np.interp(np.arange(len(MENV[k])) * D2.FHOP / HOP, np.arange(len(gl)), gl)

    def deck_cut_level(s, win):
        """dB of deck s's share of the mix (others' fitted envelopes out) over its own running 80th percentile in
        `win` fine frames: a crossfader cut is a dip there whatever the layer fit made of it (NaN where others mask)."""
        num = oth = 0.0
        for k in J[s][0]:
            if (s, k) not in ENVS:
                continue
            o = sum(ENVS[(x, k)] * deck_gain(x, k) for x in J if x != s and (x, k) in ENVS and k in J[x][0])
            num = num + np.maximum(MENV[k] - o, 0)
            oth = oth + o
        if np.isscalar(num):
            return np.full(1, np.nan)
        d = db(num + 1e-12)
        h = win // 2
        ref = np.array([np.percentile(d[max(0, i - h):i + h + 1], 80) for i in range(0, len(d), 8)])
        ref = np.repeat(ref, 8)[:len(d)]
        return np.where(10 ** (ref / 10) > 0.5 * oth, d - ref, np.nan)

    def deck_fine_level(s):
        """dB of the mix over the fitted model for deck s at fine frames (NaN where it is quiet or minor)."""
        num = den = oth = 0.0
        for k in J[s][0]:
            if (s, k) not in ENVS:
                continue
            o = sum(ENVS[(x, k)] * deck_gain(x, k) for x in J if x != s and (x, k) in ENVS and k in J[x][0])
            mine = ENVS[(s, k)] * deck_gain(s, k)
            num = num + np.maximum(MENV[k] - o, 0)
            den = den + mine
            oth = oth + o
        if np.isscalar(den):
            return np.full(1, np.nan)
        ok = (den > np.percentile(den[den > 0], 20) if (den > 0).any() else den > 0) & (den > 0.25 * oth)
        return np.where(ok, db(num + 1e-12) - db(den + 1e-12), np.nan)
    acts = []
    missing = []
    diag = {"jumps_rejected_jitter": 0, "jumps_kept": 0}

    def emit(t, deck, typ, control, value, conf, alias=(), curve=None, **kw):
        cid = caps.resolve(typ)
        a = {"t_mix": round(t0 + t, 3), "beat": round(grid.beat(t) * 2) / 2, "deck": deck, "type": typ,
             "control": control, "capability": cid, "value": value, "confidence": round(float(conf), 2)}
        if curve is not None:
            a["curve"] = [[round(t0 + x, 3), round(float(v), 3)] for x, v in curve]
        a.update(kw)
        if cid is None and typ != "unexplained_burst":
            missing.append({"type": typ, "control": control, "t_mix": a["t_mix"]})
        acts.append(a)

    def sm(x, w=3):
        y = x.copy()
        for i in range(len(x)):
            seg = x[max(0, i - w // 2): i + w // 2 + 1]
            seg = seg[np.isfinite(seg)]
            y[i] = np.median(seg) if len(seg) else np.nan
        return y

    tc = 0.5 * (edges[:-1] + edges[1:])
    for s, (ks, song_F, eqv, fv, qual, stem_rel, gainmod) in J.items():
        Rel = np.array([REL[(s, k)] for k in ks])
        Fsm = sm(sm(song_F, 5), 3)
        deck = s
        conf_of = lambda c0, c1: float(np.clip(1.2 - np.nanmean(qual[c0:c1 + 1]) / 8.0, 0.05, 0.95)) \
            if np.isfinite(qual[c0:c1 + 1]).any() else 0.1
        # fader: changepoints >= 3 dB over <= 8 cells
        segs_on = smap[s]["_any"]
        for sg in segs_on:
            c_in = int(np.searchsorted(tc, sg[1]))
            c_out = int(np.searchsorted(tc, sg[1] + sg[2])) - 1
            if c_in >= ncell:
                continue
            emit(sg[1], deck, "play/load", "control:[ChannelN],play", 1, 0.9, ("play",),
                 song_t0=round(sg[0], 2))
            run = Fsm[c_in:c_out + 1]
            if not np.isfinite(run).any():
                continue
            ref_lvl = np.nanpercentile(run, 80)
            i = 0
            while i < len(run) - 1:
                if not np.isfinite(run[i]):
                    i += 1
                    continue
                j = i
                d0 = np.sign(run[min(i + 1, len(run) - 1)] - run[i])
                while j + 1 < len(run) and np.isfinite(run[j + 1]) and d0 != 0 and \
                        (np.sign(run[j + 1] - run[j]) == d0 or (j + 2 < len(run) and np.isfinite(run[j + 2])
                                                                 and np.sign(run[j + 2] - run[j]) == d0)) and \
                        abs(run[min(j + 2, len(run) - 1)] - run[j]) > 0.4:
                    j += 1
                if j > i and abs(run[j] - run[i]) >= 4.0 and conf_of(c_in + i, c_in + j) >= 0.15:
                    curve = [(tc[c_in + q], float(10 ** ((run[q] - ref_lvl) / 20))) for q in range(i, j + 1)]
                    # v3: a hand on the fader leaves the level there (2+ beats); a gate, scratch or stop does not
                    after = run[j:j + 5]
                    held = np.isfinite(after).sum() >= 4 and np.nanmax(np.abs(after - run[j])) < 3.0
                    fconf = conf_of(c_in + i, c_in + j) * min(1.0, abs(run[j] - run[i]) / 9.0) * (1.0 if held else 0.4)
                    emit(tc[c_in + i], deck, "fader", "control:[ChannelN],volume",
                         {"from_db": round(float(run[i] - ref_lvl), 1), "to_db": round(float(run[j] - ref_lvl), 1)},
                         fconf, ("volume",), curve=curve,
                         beats=round((tc[c_in + j] - tc[c_in + i]) / grid.per, 1))
                    i = j
                i += 1
        # EQ moves and kills, filter moves: runs of a held value differing from neutral (>= 2 cells)
        last_eq = {}
        for g, name in enumerate(["low", "mid", "high"]):
            v = eqv[:, g]
            prev = 0.0
            c = 0
            while c < ncell:
                if not np.isfinite(song_F[c]):
                    c += 1
                    continue
                cur = v[c]
                j = c
                while j + 1 < ncell and np.isfinite(song_F[j + 1]) and abs(v[j + 1] - cur) <= 3.0:
                    j += 1
                if prev <= -6.0 and cur > -6.0 and j - c >= 3 and acts and last_eq.get(g) is not None:
                    acts[last_eq[g]]["until"] = round(t0 + tc[c], 2)  # the band comes back: end of that move
                    prev = cur
                elif abs(cur - prev) >= 6.0 and j - c >= 3 and cur <= -6.0:
                    kill = cur <= KILL_DB
                    emit(tc[c], deck, "eq_kill" if kill else "eq", f"control:[EqualizerRack1_[ChannelN]_Effect1],parameter{g + 1}",
                         {"band": name, "db": float(cur)} if not kill else {"band": name, "kill": True},
                         conf_of(c, j), (f"parameter{g + 1}", f"button_parameter{g + 1}"),
                         until=round(t0 + tc[j], 2))
                    last_eq[g] = len(acts) - 1
                    prev = cur
                elif j - c >= 3:
                    prev = cur
                c = j + 1
        c = 0
        prev = 0.0
        while c < ncell:
            if not np.isfinite(song_F[c]):
                c += 1
                continue
            j = c
            while j + 1 < ncell and np.isfinite(song_F[j + 1]) and abs(fv[j + 1] - fv[j]) <= 0.21 and \
                    (fv[j + 1] != 0) == (fv[c] != 0):
                j += 1
            if (abs(fv[c]) >= 0.3 or abs(fv[j]) >= 0.3) and j - c >= 3 and abs(fv[j] - prev) >= 0.3:
                curve = [(tc[q], float(fv[q])) for q in range(c, j + 1)]
                sweep = abs(fv[j] - fv[c]) >= 0.25
                emit(tc[c], deck, "filter_sweep" if sweep else "filter", "control:[QuickEffectRack1_[ChannelN]],super1",
                     {"from": float(fv[c]), "to": float(fv[j]), "kind": "LP" if fv[c] + fv[j] < 0 else "HP"},
                     conf_of(c, j), ("super1",), curve=curve, until=round(t0 + tc[j], 2))
                prev = fv[j]
            elif fv[c] == 0 and j - c >= 3:
                prev = 0.0
            c = j + 1
        # stem mutes: the stem's ref is loud, other stems of the song play, this stem is 20+ dB under
        for k, rel in stem_rel.items():
            muted = np.where(np.isfinite(rel), rel < -20, False)
            ref_loud = REL[(s, k)] > np.nanmax(Rel, 0) - 12
            m = muted & ref_loud
            c = 0
            while c < ncell:
                if m[c]:
                    j = c
                    while j + 1 < ncell and (m[j + 1] or (j + 2 < ncell and m[j + 2]) or (j + 3 < ncell and m[j + 3])):
                        j += 1
                    if j - c >= 3:
                        dep = -float(np.nanmedian(rel[c:j + 1]))
                        mc = (0.6 if src[(s, k)] == "song-map" else 1.0) * min(1.0, dep / 40) * min(1.0, (j - c) / 12)
                        emit(tc[c], deck, "stem_mute", "control:[ChannelN_StemK],mute", {"stem": k, "until": round(t0 + tc[j], 2),
                             "depth_db": round(dep, 1)}, mc, ("mute",))
                    c = j + 1
                else:
                    c += 1
        # gater vs crossfader cuts: the deck's level against its fitted model at 6 ms (an FFT frame is longer than
        # a 1/4-beat gate's half period), the other songs' placed envelopes taken out
        bfr = grid.per * D2.FFPS
        clv = deck_cut_level(s, int(2 * bfr))
        lvl = deck_fine_level(s)
        lvl = np.where(np.isnan(lvl), clv, lvl) if len(clv) == len(lvl) else lvl  # where the fit says little
        DECKLVL[s] = lvl
        done_until = -1
        step = int(bfr)
        for a_ in range(0, len(lvl) - 2 * step, step // 2):
            b_ = a_ + 2 * step
            if a_ < done_until:
                continue
            x = lvl[a_:b_]
            if np.isnan(x).mean() > 0.2:
                continue
            x = np.nan_to_num(x - np.nanmedian(x), nan=0.0)
            amp, div = D2.gate_mod(x, bfr)
            if amp < cfg.get("gate_amp_db", 6.0):
                continue
            e_ = b_
            while e_ + step <= len(lvl):
                y = np.nan_to_num(lvl[e_:e_ + step] - np.nanmedian(lvl[e_:e_ + step]), nan=0.0)
                if D2.gate_mod(y, bfr, (div,))[0] < 0.4 * amp:
                    break
                e_ += step
            prev = next((x for x in reversed(acts) if x["type"] == "gate" and x["deck"] == deck), None)
            if prev and prev["value"]["until"] >= t0 + a_ / D2.FFPS - grid.per:  # the same gate going on
                prev["value"]["until"] = round(t0 + e_ / D2.FFPS, 2)
                done_until = e_
                continue
            emit(a_ / D2.FFPS, deck, "gate", "effect:Gate/Length", {"div": f"1/{div}", "beats_param": 1 / div,
                 "depth_db": round(amp, 1), "until": round(t0 + e_ / D2.FFPS, 2)},
                 float(np.clip(amp / 20, 0.05, 0.95)), ("Length", "meta"), beats=round((e_ - a_) / bfr, 1))
            done_until = e_
        DUMP[f"cut_{s}"] = clv
        for (ca, cb, ncut, periodic, depth) in D2.cuts(clv, int(bfr), cfg.get("cut_depth_db", 12.0)):
            if periodic or depth > 60 or any(x["type"] == "gate" and x["deck"] == deck and
                               t0 + ca / D2.FFPS < x["value"]["until"] + grid.per and
                               x["t_mix"] - grid.per < t0 + cb / D2.FFPS for x in acts):
                continue
            emit(ca / D2.FFPS, deck, "crossfader", "control:[Master],crossfader", {"cuts": ncut, "kind": "cut",
                 "until": round(t0 + cb / D2.FFPS, 2), "depth_db": round(depth, 1)},
                 float(np.clip(depth / 40 + 0.1 * min(ncut, 4), 0.05, 0.95)), ("crossfader",),
                 beats=round((cb - ca) / bfr, 2))
    # jumps, loops, rolls, rate and key from the time maps (per song: the stems of one deck jump together)
    JL = []
    seen_rate = set()
    for l in layers:
        deck = l["slug"]
        bp = 60.0 / (l["bpm"] or 60.0 / grid.per)
        if l["segs"] and deck not in seen_rate:
            seen_rate.add(deck)
            r = l["segs"][0][3]
            if abs(r - 1) > 0.004:
                emit(l["segs"][0][1], deck, "rate", "control:[ChannelN],rate", round(r - 1, 4), 0.7, ("rate",))
            if abs(l["pitch"]) > 0.25:
                emit(l["segs"][0][1], deck, "key", "control:[ChannelN],pitch", l["pitch"], 0.5, ("pitch", "pitch_adjust"))
        if not l["segs"]:
            continue
        o0 = l["segs"][0][0] - l["segs"][0][3] * l["segs"][0][1]
        key = (l["slug"], l["stem"])
        OE_m = D2.onset_env(LFM[l["stem"]]) if l["stem"] in LFM else None
        OE_s = D2.onset_env(LFS[key]) if key in LFS else None
        nxt = l["segs"][2:] + [None]
        for p, q, r_ in zip(l["segs"], l["segs"][1:], nxt):
            at_p = p[0] + p[2] * p[3]
            jump = q[0] - at_p
            gap = q[1] - (p[1] + p[2])
            if abs(jump) < max(0.12, 0.45 * bp) or gap > 2.0:  # smaller = time-map jitter of the layer decoder
                continue
            jb = jump / bp
            resume = abs(q[0] - (o0 + q[3] * q[1])) < 0.15
            if jump > 0 and resume and JL and JL[-1]["deck"] == deck and JL[-1]["typ"] in ("loop", "loop_roll"):
                JL[-1]["slip"] = True
                continue
            if jump < 0 and abs(-jb - 2 ** round(math.log2(max(-jb, 1 / 16)))) < 0.15 * max(-jb, 0.25):
                sz = 2 ** round(math.log2(max(-jb, 1 / 16)))
                typ, ctl = ("loop_roll", f"control:[ChannelN],beatloop_roll_{sz:g}_activate") if sz <= 1 else \
                    ("loop", f"control:[ChannelN],beatloop_{sz:g}_activate")
                JL.append({"t": q[1] - sz * bp, "deck": deck, "typ": typ, "ctl": ctl, "size": sz, "stem": l["stem"],
                          "al": ("beatloop_N_activate", "beatloop_roll_N_activate", "loop_enabled"), "bp": bp})
            elif abs(jb - round(jb / 4) * 4) < 0.3 and abs(jb) >= 4:
                JL.append({"t": q[1], "deck": deck, "typ": "beatjump", "ctl": "control:[ChannelN],beatjump",
                          "size": round(jb), "stem": l["stem"], "al": ("beatjump_4_forward", "beatjump"), "bp": bp})
            else:
                # v2: a jump must be a stable offset change, not time-map jitter: the new offset holds for 2+ beats,
                # does not fall back to the old one right away, and fits the stem's onsets better than the old one
                off_p, off_q = p[0] - p[3] * p[1], q[0] - q[3] * q[1]
                stable = q[2] >= max(1.0, 2 * bp)
                if r_ is not None and abs((r_[0] - r_[3] * r_[1]) - off_p) < 0.15 and q[2] < 4.0:
                    stable = False
                if stable and OE_m is not None and OE_s is not None:
                    a_, b_ = q[1] * FPS, (q[1] + min(q[2], 6.0)) * FPS
                    s_new = D2.offset_support(OE_m, OE_s, a_, b_, off_q, q[3])
                    s_old = D2.offset_support(OE_m, OE_s, a_, b_, off_p, p[3])
                    if not (np.isfinite(s_new) and s_new > 0.15 and (not np.isfinite(s_old) or s_new - s_old > 0.08)):
                        stable = False
                if not stable:
                    diag["jumps_rejected_jitter"] += 1
                    continue
                diag["jumps_kept"] += 1
                JL.append({"t": q[1], "deck": deck, "typ": "hotcue_jump", "ctl": "control:[ChannelN],hotcue_N_activate",
                          "size": round(jb, 2), "to": round(q[0], 2), "stem": l["stem"], "al": ("hotcue_1_activate",),
                          "bp": bp})
    JL.sort(key=lambda x: (x["deck"], x["t"]))
    merged = []
    for x in JL:
        m = merged[-1] if merged else None
        if m and m["deck"] == x["deck"] and m["typ"] == x["typ"] and (m["size"] == x["size"] or (
                x["typ"] == "hotcue_jump" and abs(m["size"] - x["size"]) < 0.5)):
            if abs(x["t"] - m["t"]) < 0.3:  # another stem of the same deck
                m["stems"].add(x["stem"])
                m["slip"] = m.get("slip") or x.get("slip")
                continue
            if x["typ"] in ("loop", "loop_roll") and x["t"] - m["t_last"] <= x["size"] * x["bp"] * 1.1 + 0.3:
                m["ts"].add(round(x["t"], 2))
                m["repeats"] = len(m["ts"])
                m["t_last"] = x["t"]
                m["slip"] = m.get("slip") or x.get("slip")
                continue
        merged.append(dict(x, stems={x["stem"]}, repeats=1, t_last=x["t"], ts={round(x["t"], 2)}))
    for m in merged:
        val = {"size_beats" if m["typ"] != "hotcue_jump" else "jump_beats": m["size"], "stems": sorted(m["stems"])}
        if m["typ"] in ("loop", "loop_roll"):
            val.update(repeats=m["repeats"], slip=bool(m.get("slip")))
        if m.get("to") is not None:
            val["to_song_s"] = m["to"]
        # a deck jump moves all its stems; a lone stem jumping is as likely a decoder re-alignment
        conf = 0.3 if len(m["stems"]) == 1 else 0.5 + 0.1 * min(3, len(m["stems"]) - 1)
        if m["typ"] in ("hotcue_jump", "beatjump") and len(m["stems"]) == 1:
            # the deck's other stems playing on through the jump: one stem re-aligned, not a jump
            others = [k for k, v in smap[m["deck"]].items() if k not in ("_any",) and k not in m["stems"] and
                      any(x[1] <= m["t"] - 0.5 and m["t"] + 0.5 < x[1] + x[2] for x in v)]
            if others:
                diag["jumps_rejected_jitter"] += 1
                diag["jumps_kept"] -= 1
                continue
        emit(m["t"], m["deck"], m["typ"], m["ctl"], val, conf, m["al"])
    # effect tails: where a song stem stops (layer exit, phrase end), the energy the dry model lacks; classified by
    # rendering the same stem through the engine's echo and reverb (analysis by synthesis) and keeping the closest
    RESB = {k: np.maximum(MP[k][:, :nfr] - EXPL[k], 0) for k in mix}
    RES = {k: v.sum(0) for k, v in RESB.items()}
    fsim = cfg.get("flow_sim")
    tails_done = 0
    for s, (ks, song_F, eqv, fv, qual, stem_rel, gainmod) in J.items():
        for k in ks:
            g = np.nan_to_num(gainmod[k], nan=-120.0)[:, cell_of]
            C = (refs[(s, k)] * 10 ** (g / 10)).sum(0)
            Cd = db(C)
            pk = np.percentile(Cd[Cd > -100], 95) if (Cd > -100).any() else -120
            on = Cd > pk - 25
            # sustained on >= 1 beat, then off >= 1 beat
            L1 = int(grid.per * FPS)
            ends = [e for e in np.where(on[:-1] & ~on[1:])[0] if e > L1 and on[e - L1:e + 1].mean() > 0.7
                    and e + 2 * L1 < nfr and not on[e + 1:e + 1 + L1].any()]
            for e in ends:
                a, b = e + 1, e + 1 + 2 * L1
                pre = db(C[e - L1 // 2:e + 1].mean())
                post = RES[k][a:b]
                exc = db(post.mean()) - pre
                if exc < -16 or db(post.mean()) < db(EXPL[k][:, a:b].sum(0).mean() + 1e-12) - 10:
                    continue
                t = e / FPS
                vt = k == "vocals"
                env = db(post) - pre
                floorb = np.median(RESB[k][:, max(0, e - 3 * L1):e - L1], 1) if e > 3 * L1 else np.median(RESB[k], 1)
                # v2: the tail's shape first (repeats at a beat fraction = echo, one smooth decay = reverb), then
                # engine renders of both kinds with the fitted settings, plus the stock sends, decide
                tl = min(nfr, e + 1 + int(3.0 * FPS))
                env3 = db(LFR[k][:, e + 1:tl].sum(0) + 1e-12) - pre
                shape = D2.tail_shape(env3, L1) if len(env3) > 2 * L1 else {"kind": None, "comb_contrast_db": 0}
                fit = {}
                if shape.get("kind") == "echo":
                    eb = 2 ** round(math.log2(shape["echo_beats"]))
                    fit["echo"] = {"echo_time": float(np.clip(eb, 1 / 16, 4)),
                                   "echo_feedback": float(np.clip(shape["feedback"] / 0.9, 0, 1))}
                rt = shape.get("rt60_s")
                fit["reverb"] = {"reverb_decay": reverb_param(T, rt) if rt else 0.5}
                cand = {}
                if fsim and tails_done < cfg.get("max_tail_renders", 400):
                    tails_done += 1
                    ce = min(int(np.searchsorted(tc, t)), ncell - 1)
                    state = {"eq_low": eqv[ce, 0], "eq_mid": eqv[ce, 1], "eq_high": eqv[ce, 2], "filter": fv[ce]}
                    plan = [("dry", 0, {}), ("echo", 0.4, {}), ("echo", 0.8, {}), ("reverb", 0.4, {}),
                            ("reverb", 0.8, {})]
                    for ty, extra in fit.items():
                        plan += [(ty, 0.6, extra), (ty, 0.9, extra)]
                    for typ, amt, extra in plan:
                        y = tail_render(fsim, cfg, smap[s], s, k, t, amt if typ != "dry" else 0, typ, grid.per,
                                        state=dict(state, **extra))
                        if y is None:
                            continue
                        PB = bandpow(y)
                        P = PB.sum(0)
                        z = int(4.0 * FPS)
                        if len(P) < z + len(env):
                            continue
                        scale = C[e - L1 // 2:e + 1].mean() / max(P[z - L1 // 2:z + 1].mean(), 1e-12)
                        pred = db(PB[:, z + 1:z + 1 + len(env)] * scale + floorb[:, None])
                        obs = db(RESB[k][:, a:b] + 1e-12)
                        w = np.clip((obs.max(1) - (obs.max() - 40)) / 40, 0, 1)[:, None]
                        lo = obs.max() - 45
                        pred, obs = np.maximum(pred, lo), np.maximum(obs, lo)
                        cand[(typ, amt, "fit" if extra else "")] = \
                            float((np.abs(pred - obs) * w).sum() / (w.sum() * obs.shape[1] + 1e-9))
                how = "engine render match"
                if cand:
                    best = min(cand, key=cand.get)
                    dry = cand.get(("dry", 0, ""), 99)
                    other = min([v for (ty, _, _), v in cand.items() if ty not in (best[0], "dry")] or [99])
                    if best[0] == "dry" and shape.get("comb_contrast_db", 0) < 6:
                        continue
                    typ = best[0] if best[0] != "dry" else "echo"
                    amt = best[1] if best[0] != "dry" else None
                    conf = float(np.clip((dry - cand[best]) / 6 + (other - cand[best]) / 6, 0.05, 0.9))
                    # a clear comb of repeats is an echo whatever the stock renders say; a smooth line is a reverb
                    if shape.get("kind") == "echo" and shape["comb_contrast_db"] >= 6 and typ != "echo":
                        typ, how, conf = "echo", "tail shape (repeats) over render", max(conf, 0.4)
                    elif shape.get("kind") == "reverb" and shape.get("line_resid_db", 9) < 1.5 and typ != "reverb" \
                            and shape.get("comb_contrast_db", 0) < 2:
                        typ, how, conf = "reverb", "tail shape (smooth decay) over render", max(conf, 0.35)
                    if conf < 0.2:
                        continue
                else:
                    typ = shape.get("kind") or "reverb"
                    amt, conf, how = None, 0.3 if shape.get("kind") else 0.15, "tail shape"
                decay = float(np.polyfit(np.arange(len(env)) / FPS, env, 1)[0])
                capid = "effect:Echo/Send" if typ == "echo" else "effect:Reverb/Send"
                val = {"stem": k, "send": amt, "wet_db": round(exc, 1), "decay_db_s": round(decay, 1), "fit": how,
                       "shape": shape}
                if typ == "echo" and "echo" in fit:
                    val.update(echo_beats=shape["echo_beats"], feedback=shape["feedback"], engine=fit["echo"])
                elif typ == "reverb":
                    val.update(rt60_s=shape.get("rt60_s"), engine=fit["reverb"])
                emit(t - grid.per, s, typ, capid, val, conf, ("Send",), vocal_tail=vt,
                     candidates={f"{a_}:{b_}{':' + c_ if c_ else ''}": round(v, 2) for (a_, b_, c_), v in cand.items()},
                     tail_at=round(t0 + t, 2))

    # one tail per deck and moment: the stems vote, the most confident wins, the rest kept as alternatives
    tails = sorted([a for a in acts if a["type"] in ("echo", "reverb")], key=lambda a: -a["confidence"])
    keep = []
    for a in tails:
        k = next((b for b in keep if b["deck"] == a["deck"] and abs(b["t_mix"] - a["t_mix"]) < grid.per), None)
        if k is None:
            keep.append(a)
        else:
            k.setdefault("alternatives", []).append({"type": a["type"], "stem": a["value"]["stem"],
                                                     "confidence": a["confidence"]})
            k["vocal_tail"] = k.get("vocal_tail") or a.get("vocal_tail")
    acts[:] = [a for a in acts if a["type"] not in ("echo", "reverb")] + keep
    bfr = grid.per * FPS
    # v2: the burst candidates first (residual bursts of 0.15 s to 4 beats per stem), then the detectors that may
    # explain them: samples, scratches, brakes / backspins
    bursts = []
    for k in mix:
        mm = MP[k][:, :nfr].sum(0)
        res = RES[k]
        expl = EXPL[k].sum(0)
        hot = (db(res) - np.percentile(db(mm), 95) > -12) & (db(res) - db(expl + 1e-12) > 6)
        # v3: or the stem's spectrum stops looking like the placed songs (a scratch or a stop keeps the level)
        sim = (D2._norm(LFM[k]) * D2._norm(LFE[k])).sum(0)
        loud = db(mm) > np.percentile(db(mm), 95) - 20
        hot |= loud & (sim < np.median(sim[loud]) - cfg.get("mismatch_drop", 0.25)) if loud.any() else False
        c = 0
        while c < nfr:
            if hot[c]:
                j = c
                while j + 1 < nfr and (hot[j + 1] or (j + 2 < nfr and hot[j + 2])):
                    j += 1
                L = (j - c) / FPS
                if 0.15 < L < 4 * grid.per:
                    bursts.append({"stem": k, "a": c, "b": j, "explained_by": None})
                c = j + 1
            else:
                c += 1
    # samples: DJ Sugar's built-in pads plus common DJ one-shots, by cross-correlation on the residual of all stems
    hits = []
    if cfg.get("sample_dirs"):
        bank = D2.sample_bank(cfg["sample_dirs"], load=load)
        RALL = sum(LFR.values())
        hits = D2.match_samples(RALL, bank, threshold=cfg.get("sample_threshold", 0.6))
        diag["sample_bank"] = len(bank)
        for h in hits:
            emit(h["t"], "sampler", "sample", "control:[SamplerN],cue_gotoandplay",
                 {"name": h["name"], "file": os.path.relpath(h["path"], cfg.get("repo", "/")) if cfg.get("repo")
                  else os.path.basename(h["path"]), "gain_db": h["gain_db"], "seconds": h["seconds"],
                  "dj_one_shot": h["dj_one_shot"], "runner_up_score": h["second"], "explained": h["explained"]},
                 float(np.clip((h["score"] - 0.5) * 2 * (1.0 if h["dj_one_shot"] else 0.6), 0.05, 0.95)),
                 ("cue_gotoandplay",), score=h["score"])
            for bu in bursts:
                if bu["explained_by"] is None and bu["a"] < h["frame"] + h["seconds"] * FPS and h["frame"] < bu["b"]:
                    bu["explained_by"] = "sample"

    def region_rate(slug, k, fa, fb, extend_map=False):
        """Rate trace of song `slug`'s stem k over mix frames fa..fb (the other songs' explanation taken out)."""
        if (slug, k) not in LFS or (slug, k) not in LFP:
            return None
        segs = smap[slug].get(k) or smap[slug]["_any"]
        u = D2.song_frame_map(segs, nfr)[fa:fb]
        if extend_map and np.isfinite(u).any():
            i0 = np.flatnonzero(np.isfinite(u))
            last = i0[-1]
            u[last + 1:] = u[last] + np.arange(1, len(u) - last)
            u[:i0[0]] = u[i0[0]] - np.arange(i0[0], 0, -1)
        if not np.isfinite(u).all():
            return None
        g = np.nan_to_num(J[slug][6][k][:, cell_of[fa:fb]], nan=-120.0)[band_of_lf] if k in J[slug][6] else 0.0
        others = np.maximum(LFE[k][:, fa:fb] - LFP[(slug, k)][:, fa:fb] * 10 ** (g / 10), 0)
        Lm = np.maximum(LFM[k][:, fa:fb] - others, 0)
        rr = D2.rate_track(Lm, LFS[(slug, k)], u)
        e = db(Lm.sum(0) + 1e-12)
        return None if rr is None else rr + (e > e.max() - 40,)  # and where the deck sounds (a stop is silent)

    def playing_songs(k, f):
        t = f / FPS
        return [sl for sl in smap if (sl, k) in LFP and any(x[1] <= t < x[1] + x[2] for x in smap[sl].get(k) or
                                                            smap[sl]["_any"])]

    def emit_stop(sl, k, fa, rate, on, kind, gain):
        if any(a_["deck"] == sl and ((a_["type"] in ("brake", "backspin") and abs(a_["t_mix"] - t0 - fa / FPS) < 3) or
               (a_["type"] in ("hotcue_jump", "loop", "loop_roll") and abs(a_["t_mix"] - t0 - fa / FPS - 1.0) < 2 * grid.per))
               for a_ in acts):  # a jump or loop seam is not a stop
            return
        moving = np.flatnonzero((np.abs(rate) > 0.35) & on)
        stop = (fa + (moving[-1] if len(moving) else len(rate) - 1)) / FPS
        start_i = int(np.argmax(rate < 0.85)) if kind == "brake" else int(np.argmax(rate < 0))
        emit(fa / FPS + start_i / FPS, sl, kind, f"control:[ChannelN],{'brake' if kind == 'brake' else 'spinback'}",
             {"stem": k, "seconds": round(max(0.1, stop - (fa / FPS + start_i / FPS)), 2),
              "sim_gain": round(gain, 3)}, float(np.clip(gain * 5, 0.1, 0.9)), (kind,),
             curve=[(fa / FPS + i / FPS, float(rate[i])) for i in range(0, len(rate), 2)])

    # scratches: the bursts on a playing song's stem, rate-tracked
    n_rate = 0
    for bu in sorted(bursts, key=lambda x: x["a"]):
        if bu["explained_by"] or n_rate >= cfg.get("max_rate_tracks", 500):
            continue
        k = bu["stem"]
        fa, fb = max(0, bu["a"] - int(0.3 * FPS)), min(nfr, bu["b"] + int(0.3 * FPS))
        fb = min(fb, fa + int(4 * FPS))
        for sl in playing_songs(k, (fa + fb) // 2):
            n_rate += 1
            rr = region_rate(sl, k, fa, fb)
            if rr is None:
                continue
            rate, sim, nom, on = rr
            kind, gain = D2.classify_rate(rate, sim, nom, bfr, on)
            fa2, fb2 = max(0, bu["a"] - int(1.0 * FPS)), min(nfr, bu["a"] + int(2.5 * FPS))
            r2 = region_rate(sl, k, fa2, fb2, extend_map=True)  # a stop seen whole wins over a scratch
            if r2 is not None:
                kind2, gain2 = D2.classify_rate(r2[0], r2[1], r2[2], bfr, r2[3])
                DUMP[f"rate_{sl}_{k}_{fa2}"] = np.stack([r2[0], r2[1], r2[2], r2[3].astype(float)])
                if kind2 in ("brake", "backspin"):
                    emit_stop(sl, k, fa2, r2[0], r2[3], kind2, gain2)
                    bu["explained_by"] = "scratch"
                    break
            if kind == "scratch":
                pts = [(fa / FPS + i / FPS, float(rate[i])) for i in range(0, len(rate), 2)]
                emit(fa / FPS, sl, "scratch", "control:[ChannelN],scratch2",
                     {"stem": k, "min_rate": float(rate.min()), "max_rate": float(rate.max()),
                      "flips": int(np.sum(np.diff(np.sign(rate)) != 0)), "sim_gain": round(gain, 3),
                      "until": round(t0 + fb / FPS, 2)}, float(np.clip(gain * 5, 0.1, 0.9)),
                     ("scratch2", "scratch2_enable"), curve=pts)
                bu["explained_by"] = "scratch"
                break
    # brakes and backspins: where a deck stops, the last moments rate-tracked past the map's end
    for sl in smap:
        ends = [sg[1] + sg[2] for sg in smap[sl]["_any"]]
        if sl in J:  # and where the deck falls silent inside its map (a stop the layer decoder kept playing)
            F = np.nan_to_num(J[sl][1], nan=-120.0)
            hi = np.nanpercentile(J[sl][1], 80) if np.isfinite(J[sl][1]).any() else 0.0
            ends += [edges[c + 1] for c in range(2, ncell - 2) if F[c - 2:c + 1].min() > hi - 10 and
                     F[c + 1:c + 3].max() < hi - 20]
        for end in sorted(ends):
            if end > n_sec - 0.3:
                continue
            k = max((k for k in mix if (sl, k) in LFP), default=None,
                    key=lambda k: LFP[(sl, k)][:, max(0, int((end - 2) * FPS)):int(end * FPS)].sum())
            if k is None:
                continue
            fa, fb = max(0, int((end - 1.0) * FPS)), min(nfr, int((end + 2.5) * FPS))
            rr = region_rate(sl, k, fa, fb, extend_map=True)
            n_rate += 1
            if rr is None:
                continue
            rate, sim, nom, on = rr
            kind, gain = D2.classify_rate(rate, sim, nom, bfr, on)
            DUMP[f"rate_{sl}_{k}_{fa}"] = np.stack([rate, sim, nom, on.astype(float)])
            if kind in ("brake", "backspin"):
                emit_stop(sl, k, fa, rate, on, kind, gain)
    diag["rate_tracks"] = n_rate
    # flanger / phaser: v3 moving-notch profiles over frequency (phase free) in a stem against its song; the
    # windows that stand out of the stem's own baseline are matched to engine renders of both (and dry)
    flph = []
    W4 = int(4 * bfr)
    for sl, (ks, song_F, eqv, fv, qual, stem_rel, gainmod) in J.items():
        for k in ks:
            if (sl, k) not in LFP or k == "bass":
                continue
            P = LFP[(sl, k)] * 10 ** (np.nan_to_num(gainmod[k], nan=-120.0)[:, cell_of][band_of_lf] / 10)
            vals = []
            for fa in range(0, nfr - W4, W4 // 4):
                if P[:, fa:fa + W4].sum(0).min() <= 0 or LFE[k][:, fa:fa + W4].sum() <= 0:
                    continue
                if P[:, fa:fa + W4].sum() / max(LFE[k][:, fa:fa + W4].sum(), 1e-12) < cfg.get("mod_share", 0.5):
                    continue
                pr = D2.mod_profile(LFM[k], LFE[k], fa, fa + W4)
                if pr is not None:
                    vals.append((fa, pr))
            if len(vals) < 6:
                continue
            base = np.median(np.array([v for _, v in vals]), 0)
            ex = np.nan_to_num(np.array([float(np.nanmean(v - base)) for _, v in vals]), nan=-9.0)
            DUMP[f"ex_{sl}_{k}"] = np.array([[fa for fa, _ in vals], ex])
            med = np.median(ex)
            mad = min(np.median(np.abs(ex - med)), 0.2) + 1e-3
            for (fa, pr), x in zip(vals, ex):
                if x > med + 2 * mad and x > cfg.get("mod_excess_db", 0.5):
                    flph.append((x, sl, k, fa, fa + W4, pr, base))
    flph.sort(key=lambda z: -z[0])
    n_fl = 0
    for x, sl, k, fa, fb, pr, base in flph[:cfg.get("max_flanger_renders", 60)]:
        near = [a_ for a_ in acts if a_["type"] in ("flanger", "phaser") and a_["deck"] == sl and
                a_["t_mix"] - 4 * grid.per < t0 + fa / FPS < a_["value"]["until"] + grid.per]
        if near:  # the same sweep going on
            near[0]["value"]["until"] = max(near[0]["value"]["until"], round(t0 + fb / FPS, 2))
            continue
        n_fl += 1
        y0 = stretch_render(fsim, cfg, smap[sl], sl, k, fa / FPS, fb / FPS, {}) if fsim else None
        if y0 is None:
            continue
        dry_lf = D2.lfspec(y0)
        dist = {"dry": float(np.mean(np.abs(pr - base)))}
        shape = {}
        for typ in ("flanger", "phaser"):
            y = stretch_render(fsim, cfg, smap[sl], sl, k, fa / FPS, fb / FPS, {typ: 0.9})
            if y is None:
                continue
            Lr = D2.lfspec(y)
            m_ = min(Lr.shape[1], dry_lf.shape[1])
            ren = D2.mod_profile(Lr[:, :m_], dry_lf[:, :m_], 0, m_)
            if ren is not None:
                dist[typ] = float(np.mean(np.abs(pr - np.sqrt(base ** 2 + ren ** 2))))
                shape[typ] = float(np.corrcoef(pr - base, ren)[0, 1]) if np.std(pr - base) > 0 and np.std(ren) > 0 else -1
        best = min(dist, key=dist.get)
        if best != "dry" and len(shape) == 2:
            best = max(shape, key=shape.get)
        DUMP[f"notch_{sl}_{k}_{fa}"] = np.concatenate([[x, dist["dry"], dist.get("flanger", -1), dist.get("phaser", -1),
                                                         shape.get("flanger", -2), shape.get("phaser", -2)], pr, base])
        if best == "dry":
            continue
        margin = shape[best] - min(shape.values()) if len(shape) == 2 else 0.0
        conf = float(np.clip((dist["dry"] - min(dist.values())) / max(dist["dry"], 1e-6) + margin, 0.05, 0.95))
        emit(fa / FPS, sl, best, f"effect:{best.capitalize()}/Depth", {"stem": k, "meta": 0.9,
             "excess_db": round(float(x), 2), "until": round(t0 + fb / FPS, 2)}, conf, ("meta",),
             candidates={kk: round(v, 2) for kk, v in dist.items()})
    diag["flanger_phaser_renders"] = n_fl
    # crossfader swaps: two decks moving opposite ways at once by 6+ dB each, within a beat: one hand, one control
    fad = [a_ for a_ in acts if a_["type"] == "fader"]
    used = set()
    for i, x in enumerate(fad):
        for j, y in enumerate(fad):
            if j <= i or i in used or j in used or x["deck"] == y["deck"]:
                continue
            dx = x["value"]["to_db"] - x["value"]["from_db"]
            dy = y["value"]["to_db"] - y["value"]["from_db"]
            if dx * dy < 0 and min(abs(dx), abs(dy)) >= 6 and abs(x["t_mix"] - y["t_mix"]) <= grid.per and \
                    abs(x.get("beats", 0) - y.get("beats", 0)) <= 1.5:
                used |= {i, j}
                into, out_ = (x, y) if dx > 0 else (y, x)
                emit(min(x["t_mix"], y["t_mix"]) - t0, f"{out_['deck']}->{into['deck']}", "crossfader",
                     "control:[Master],crossfader", {"kind": "swap", "from_deck": out_["deck"], "to_deck": into["deck"],
                                                     "beats": max(x.get("beats", 0), y.get("beats", 0))},
                     min(x["confidence"], y["confidence"]), ("crossfader",))
    gone = {id(fad[i]) for i in used}
    acts[:] = [a_ for a_ in acts if id(a_) not in gone]
    diag["bursts_total"] = len(bursts)
    diag["bursts_explained"] = {w: sum(1 for bu in bursts if bu["explained_by"] == w) for w in ("sample", "scratch")}
    # what is still unexplained
    for bu in bursts:
        if bu["explained_by"]:
            continue
        L = (bu["b"] - bu["a"]) / FPS
        emit(bu["a"] / FPS, "?", "unexplained_burst", "unknown:one_shot", {"stem": bu["stem"], "beats": round(L / grid.per, 2)},
             0.15, (), note="no sample, scratch or brake match")
    # per-stem share of mix energy the fitted actions explain
    meta_expl = {k: round(float(1 - RES[k].sum() / max(MP[k][:, :nfr].sum(), 1e-9)), 3) for k in mix}
    # per-type confidence floors from the synthetic sweep (sweep.py), never tuned on a real set
    th = json.load(open(cfg["thresholds"])) if cfg.get("thresholds") else {}
    diag["dropped_below_threshold"] = sum(1 for a in acts if a["confidence"] < th.get(a["type"], 0.0))
    acts[:] = [a for a in acts if a["confidence"] >= th.get(a["type"], 0.0)]
    acts.sort(key=lambda a: a["t_mix"])
    if cfg.get("dump"):
        np.savez_compressed(cfg["dump"], **DUMP, **{f"lvl_{d}": v for d, v in DECKLVL.items()},
                            **{f"cand_{i}": np.array([z[0], z[3]]) for i, z in enumerate(flph)})
    return acts, missing, {"grid_bpm": round(60 / grid.per, 2), "seconds": n_sec, "capabilities": caps.source,
                           "templates": T.get("source"), "cells": ncell, "explained_after_fit": meta_expl,
                           "tail_renders": tails_done, "v2": diag}


def stats(acts, seconds):
    from collections import Counter

    real = [a for a in acts if a["type"] not in ("play/load", "unexplained_burst")]
    by = Counter(a["type"] for a in acts)
    beats = Counter(a["beat"] for a in real)
    sim = Counter(v for v in beats.values())
    vt = [a for a in real if a["type"] in ("echo", "reverb")]
    return {"actions": len(real), "per_minute": round(len(real) / (seconds / 60), 2), "per_type": dict(by),
            "per_type_conf_ge_0.5": dict(Counter(a["type"] for a in real if a["confidence"] >= 0.5)),
            "simultaneous_controls_same_halfbeat": {str(k): v for k, v in sorted(sim.items())},
            "max_simultaneous": max(beats.values()) if beats else 0,
            "fx_on_vocal_tails": sum(1 for a in vt if a.get("vocal_tail")), "fx_tails_total": len(vt),
            "with_capability": sum(1 for a in real if a["capability"]),
            "missing_capability": sum(1 for a in real if not a["capability"])}


# ---------------------------------------------------------------- synthetic ground truth (engine-rendered)
ONLY_CV = {"eq": {"eq_low", "eq_mid", "eq_high"}, "filter_sweep": {"filter"}, "echo": {"echo", "echo_time", "echo_feedback"},
           "reverb": {"reverb", "reverb_decay"}, "gate": {"gate", "gate_beats"}, "flanger": {"flanger"}, "phaser": {"phaser"}}
BASE_GT = ("fader", "loop", "loop_roll", "hotcue_jump")


def synth(flow_sim, stemdir, out, seed=7, sample_dirs=(), only=None):
    """60 s, 3 songs as stem layers on decks, known actions rendered by DJ Sugar's engine (flow_sim score): fader,
    EQ, filter, loops, rolls, jumps, stem mutes, gate, flanger / phaser, echo (time, feedback) / reverb (decay),
    scratch, brake / backspin, crossfader cuts and sampler one-shots. `only` (env ACT_ONLY): an isolated probe,
    that action type alone over the fades, loops and jumps."""
    rng = np.random.default_rng(seed)
    os.makedirs(out, exist_ok=True)
    songs = sorted(d for d in os.listdir(stemdir) if os.path.isdir(os.path.join(stemdir, d)))
    have = {s: [k for k in STEMS if audio(os.path.join(stemdir, s), k)] for s in songs}
    songs = [s for s in songs if len(have[s]) >= 3]
    pick = list(rng.choice(songs, 3, replace=False))
    bpm = 128.0
    bp = 60 / bpm
    dur = 128 * bp
    plan = [(pick[0], 0.0, 64 * bp, 40.0), (pick[1], 24 * bp, 96 * bp, 50.0), (pick[2], 72 * bp, dur, 60.0)]
    mods = ["flanger", "phaser"] if seed % 2 == 0 else ["phaser", "flanger"]
    tails = ["echo", "reverb"] if rng.random() < 0.5 else ["reverb", "echo"]
    gt, layers, dec_layers = [], [], []
    for si, (s, a, b, st) in enumerate(plan):
        b = min(b, dur)
        segs = [[st, a, b - a, 1.0]]
        mid = a + round((b - a) / 2 / bp) * bp
        kind = ["loop_roll", "loop", "hotcue_jump"][si]
        if kind == "loop_roll":
            size, n_rep = 0.5, 8
            p0 = st + (mid - a)
            segs = [[st, a, mid - a, 1.0]] + [[p0, mid + i * size * bp, size * bp, 1.0] for i in range(n_rep)]
            t_after = mid + n_rep * size * bp
            segs.append([p0 + n_rep * size * bp, t_after, b - t_after, 1.0])
            gt.append({"type": "loop_roll", "t": mid, "deck": s, "size": size})
        elif kind == "loop":
            size = 4.0
            p0 = st + (mid - a) - size * bp
            segs = [[st, a, mid - a, 1.0], [p0, mid, size * bp, 1.0], [p0, mid + size * bp, b - mid - size * bp, 1.0]]
            gt.append({"type": "loop", "t": mid - size * bp, "deck": s, "size": size})
        else:
            p0 = st + (mid - a) + 23.3
            segs = [[st, a, mid - a, 1.0], [p0, mid, b - mid, 1.0]]
            gt.append({"type": "hotcue_jump", "t": mid, "deck": s})
        cv = {"gain": [[a, 0.0], [a + 8 * bp, 1.0]]}
        events = []
        if si > 0:
            gt.append({"type": "fader", "t": a, "deck": s})
        if si == 2:
            d0 = a + 12 * bp
            cv["gain"] += [[d0, 1.0], [d0 + 4 * bp, 0.35], [d0 + 12 * bp, 0.35], [d0 + 16 * bp, 1.0]]
            gt.append({"type": "fader", "t": d0, "deck": s})
            gt.append({"type": "fader", "t": d0 + 12 * bp, "deck": s})
        t_eq = a + 16 * bp + (8 * bp if si == 1 else 0)
        val = -26.0 if si == 0 else -12.0
        name = ["eq_low", "eq_high", "eq_mid"][si]
        cv[name] = [[t_eq - 0.01, 0.0], [t_eq, val], [t_eq + 8 * bp, val], [t_eq + 8 * bp + 0.01, 0.0]]
        gt.append({"type": "eq_kill" if val <= KILL_DB else "eq", "t": t_eq, "deck": s, "band": name[3:]})
        if si < 2:
            tf = b - 16 * bp
            fvv = -0.8 if si == 0 else 0.7
            cv["filter"] = [[tf, 0.0], [tf + 8 * bp, fvv], [b, fvv]]
            gt.append({"type": "filter_sweep", "t": tf, "deck": s})
            # the exit tail: echo with a fitted time / feedback, or reverb with a decay
            typ = tails[si]
            if typ == "echo":
                eb = float(rng.choice([0.25, 0.5, 1.0]))
                fb = float(np.round(rng.uniform(0.3, 0.8), 2))
                cv["echo"] = [[b - 2 * bp, 0.0], [b - 2 * bp + 0.01, 0.8]]
                cv["echo_time"] = [[0.0, eb]]
                cv["echo_feedback"] = [[0.0, fb]]
                gt.append({"type": "echo", "t": b, "deck": s, "echo_beats": eb, "feedback": fb})
            else:
                dc = float(np.round(rng.uniform(0.3, 0.9), 2))
                cv["reverb"] = [[b - 2 * bp, 0.0], [b - 2 * bp + 0.01, 0.8]]
                cv["reverb_decay"] = [[0.0, dc]]
                gt.append({"type": "reverb", "t": b, "deck": s, "decay": dc})
            # flanger / phaser for 6 beats
            m0 = a + (38 if si == 0 else 34) * bp
            cv[mods[si]] = [[m0 - 0.01, 0.0], [m0, 0.9], [m0 + 6 * bp, 0.9], [m0 + 6 * bp + 0.01, 0.0]]
            gt.append({"type": mods[si], "t": m0, "deck": s})
        if si == 0:  # gate, 1/4 beat, 8 beats
            g0 = a + 4 * bp
            cv["gate"] = [[g0 - 0.01, 0.0], [g0, 1.0], [g0 + 8 * bp, 1.0], [g0 + 8 * bp + 0.01, 0.0]]
            cv["gate_beats"] = [[0.0, 0.25]]
            gt.append({"type": "gate", "t": g0, "deck": s, "div": "1/4"})
        if si == 1:  # a baby scratch, 2 beats: forward / back each quarter beat
            sc0 = a + 28 * bp
            pts = []
            for q in range(8):
                r = 1.6 if q % 2 == 0 else -1.6
                pts += [[sc0 + q * bp / 4 + 0.01, r], [sc0 + (q + 1) * bp / 4 - 0.01, r]]
            events.append({"type": "scratch", "rate": pts})
            gt.append({"type": "scratch", "t": sc0, "deck": s})
        if si == 2:
            bt = a + 50 * bp
            if seed % 2 == 0:
                events.append({"type": "brake", "t": bt, "seconds": 1.5})
                gt.append({"type": "brake", "t": bt, "deck": s})
            else:
                events.append({"type": "backspin", "t": bt, "seconds": 1.0})
                gt.append({"type": "backspin", "t": bt, "deck": s})
        mute = {1: ("drums", a + 40 * bp), 2: ("vocals", a + 32 * bp)}.get(si) if only in (None, "stem_mute") else None
        if mute and mute[0] not in have[s]:
            mute = (have[s][0], mute[1])
        for k in have[s]:
            ss = [list(x) for x in segs]
            if mute and mute[0] == k:
                m0_, m1_ = mute[1], mute[1] + 8 * bp
                cut = []
                for x in ss:
                    x0, x1 = x[1], x[1] + x[2]
                    if x1 <= m0_ or x0 >= m1_:
                        cut.append(x)
                        continue
                    if x0 < m0_:
                        cut.append([x[0], x0, m0_ - x0, x[3]])
                    if x1 > m1_:
                        cut.append([x[0] + (m1_ - x0) * x[3], m1_, x1 - m1_, x[3]])
                ss = cut
            lay = {"id": f"{si}{k}", "song": s, "file": os.path.abspath(audio(os.path.join(stemdir, s), k)), "stem": k,
                   "segments": ss, "curves": cv, "events": events}
            if si == 2:
                lay["xfader"] = "right"
            layers.append(lay)
            dec_layers.append({"id": f"{si}{k}", "song": s, "slug": s, "file": audio(os.path.join(stemdir, s), k),
                               "stem": k, "segments": segs, "played": str({"bpm": bpm})})
        if mute:
            gt.append({"type": "stem_mute", "t": mute[1], "deck": s, "stem": mute[0]})
    # crossfader cuts on deck 3 (right side): shut for an eighth of a beat, irregularly, over 2 beats
    x0 = 76 * bp
    xf = [[0.0, 1.0]]  # fully over to the right: deck 3 open whatever the curve; decks 1-2 are not on it
    for q0, q1 in ((0.0, 0.25), (0.5, 0.625), (1.0, 1.375), (1.75, 1.875)):
        xf += [[x0 + q0 * bp, 1.0], [x0 + q0 * bp + 0.005, -1.0], [x0 + q1 * bp, -1.0], [x0 + q1 * bp + 0.005, 1.0]]
    gt.append({"type": "crossfader", "t": x0, "deck": pick[2]})
    # sampler one-shots: three DJ one-shots from the built-in bank
    samples = []
    pool = []
    for d in sample_dirs:
        pool += [os.path.join(d, p_) for p_ in sorted(os.listdir(d)) if p_.lower().endswith((".ogg", ".wav")) and
                 any(w in p_.lower() for w in ("horn", "siren", "rewind", "9mm", "ak47", "laser", "impact", "another"))]
    if pool:
        for tb in sorted(rng.choice([10, 45, 70, 90, 115], 3, replace=False)):
            f = str(rng.choice(pool))
            samples.append({"file": os.path.abspath(f), "t": float(tb * bp), "gain": 0.7, "seconds": 2.0})
            gt.append({"type": "sample", "t": float(tb * bp), "deck": "sampler",
                       "name": os.path.splitext(os.path.basename(f))[0]})
    if only:
        keep = {"gain"} | ONLY_CV.get(only, set())
        for lay in layers:
            lay["curves"] = {k: v for k, v in lay["curves"].items() if k in keep}
            lay["events"] = [e for e in lay["events"] if e["type"] == only]
        xf = xf if only == "crossfader" else [[0.0, 1.0]]
        samples = samples if only == "sample" else []
        gt = [g for g in gt if g["type"] in BASE_GT + (only,) or (only == "eq" and g["type"] == "eq_kill")]
    sc = {"rate": 44100, "seconds": dur, "layers": layers, "crossfader": xf, "samples": samples}
    json.dump(sc, open(os.path.join(out, "score_gt.json"), "w"), indent=1)
    json.dump({"layers": dec_layers}, open(os.path.join(out, "score_decoder_input.json"), "w"), indent=1)
    json.dump({"bpm": bpm, "actions": sorted(gt, key=lambda x: x["t"])}, open(os.path.join(out, "gt.json"), "w"),
              indent=1)
    subprocess.run([flow_sim, "score", "--score", os.path.join(out, "score_gt.json"), "--out",
                    os.path.join(out, "mix.wav"), "--stems", os.path.join(out, "stems")], check=True)
    # the sampler plays through the master; a separator puts one-shots into "other"
    sp_ = os.path.join(out, "stems", "sample.wav")
    if os.path.exists(sp_):
        o, sr_ = sf.read(os.path.join(out, "stems", "other.wav"), dtype="float32")
        x, _ = sf.read(sp_, dtype="float32")
        m_ = min(len(o), len(x))
        sf.write(os.path.join(out, "stems", "other.wav"), o[:m_] + x[:m_], sr_)
        os.remove(sp_)
    print("synth ->", out, len(gt), "gt actions")


def evaluate(gt_path, det_path, tol_beats=2.0):
    """Paths, or the loaded gt dict and action list."""
    gt = json.load(open(gt_path)) if isinstance(gt_path, str) else gt_path
    det = json.load(open(det_path))["actions"] if isinstance(det_path, str) else det_path
    bp = 60 / gt["bpm"]
    types = sorted({g["type"] for g in gt["actions"]} | {d["type"] for d in det if d["type"] not in
                                                          ("play/load", "unexplained_burst", "rate", "key")})
    res = {}
    for ty in types:
        G = [g for g in gt["actions"] if g["type"] == ty]
        D = [d for d in det if d["type"] == ty or (ty == "filter_sweep" and d["type"] == "filter")]
        used = set()
        tp = 0
        for g in G:
            for i, d in enumerate(D):
                if i in used or d["deck"] != g["deck"]:
                    continue
                tol = tol_beats * bp * (4 if ty in ("fader", "filter_sweep") else 1)
                if ty == "sample":
                    tol = 0.5 * bp
                if abs(d["t_mix"] - g["t"]) <= tol:
                    used.add(i)
                    tp += 1
                    break
        res[ty] = {"gt": len(G), "detected": len(D), "tp": tp, "recall": round(tp / len(G), 2) if G else None,
                   "precision": round(len(used) / len(D), 2) if D else None}
    G = [g for g in gt["actions"] if g["type"] in ("echo", "reverb")]
    D = [d for d in det if d["type"] in ("echo", "reverb")]
    tp = sum(1 for g in G if any(d["deck"] == g["deck"] and abs(d["t_mix"] - g["t"]) <= tol_beats * bp for d in D))
    typed = sum(1 for g in G if any(d["deck"] == g["deck"] and abs(d["t_mix"] - g["t"]) <= tol_beats * bp
                                    and d["type"] == g["type"] for d in D))
    # fitted settings of the tails found with the right type
    prm = []
    for g in G:
        d = next((d for d in D if d["deck"] == g["deck"] and abs(d["t_mix"] - g["t"]) <= tol_beats * bp
                  and d["type"] == g["type"]), None)
        if d is None:
            continue
        v = d["value"]
        if g["type"] == "echo":
            prm.append({"type": "echo", "gt_beats": g.get("echo_beats"), "fit_beats": v.get("echo_beats"),
                        "gt_feedback": g.get("feedback"), "fit_feedback": v.get("feedback")})
        else:
            prm.append({"type": "reverb", "gt_decay": g.get("decay"),
                        "fit_decay": (v.get("engine") or {}).get("reverb_decay"), "fit_rt60_s": v.get("rt60_s")})
    S = [g for g in gt["actions"] if g["type"] == "sample"]
    named = sum(1 for g in S if any(d["type"] == "sample" and abs(d["t_mix"] - g["t"]) <= 0.5 * bp and
                                     d["value"].get("name") == g.get("name") for d in det))
    if S:
        res["sample"]["name_correct"] = named
    res["tail_settings"] = prm
    res["fx_tail (echo or reverb)"] = {"gt": len(G), "detected": len(D), "tp": tp,
                                       "recall": round(tp / len(G), 2) if G else None,
                                       "precision": round(tp / len(D), 2) if D else None,
                                       "type_correct": typed}
    return res


# ---------------------------------------------------------------- rebuild with / without actions
def rebuild(cfg, acts_path, out):
    """Two flow_sim scores over the window: layers only, and layers + decoded fader/EQ/filter/echo/reverb curves."""
    score = json.load(open(cfg["score"]))
    layers = norm_layers(score, cfg.get("score_t0", cfg.get("t0", 0.0)))
    acts = json.load(open(acts_path))["actions"]
    t0 = cfg.get("t0", 0.0)
    clip0, clip1 = cfg.get("clip", [0, 30])
    os.makedirs(out, exist_ok=True)
    side, xf = {}, []
    for with_acts in (False, True):
        L = []
        for l in layers:
            segs = []
            for s0, m0, d, r in l["segs"]:
                a, b = max(m0, clip0), min(m0 + d, clip1)
                if b - a > 0.05:
                    segs.append([round(s0 + (a - m0) * r, 4), round(a - clip0, 4), round(b - a, 4), r])
            if not segs:
                continue
            f = audio(os.path.join(cfg.get("orig_stems_44k") or cfg["orig_stems"], l["slug"]), l["stem"])
            if not f:
                continue  # the song's stem file was never fetched: the layer can't be rebuilt
            curves = {}
            events = []
            if with_acts:
                mine = [a for a in acts if a["deck"] == l["slug"]]
                for a in mine:
                    t = a["t_mix"] - t0 - clip0
                    if a["type"] == "fader" and a.get("curve"):
                        curves.setdefault("gain", []).extend([[x - t0 - clip0, v] for x, v in a["curve"]])
                    elif a["type"] in ("eq", "eq_kill"):
                        name = "eq_" + a["value"]["band"]
                        v = -26.0 if a["value"].get("kill") else a["value"]["db"]
                        u = a.get("until", a["t_mix"] + 1) - t0 - clip0
                        curves.setdefault(name, []).extend([[t - 0.01, 0.0], [t, v], [u, v], [u + 0.01, 0.0]])
                    elif a["type"] in ("filter", "filter_sweep") and a.get("curve"):
                        curves.setdefault("filter", []).extend([[x - t0 - clip0, v] for x, v in a["curve"]])
                    elif a["type"] in ("echo", "reverb") and a["value"].get("stem") == l["stem"]:
                        c = "echo" if a["type"] == "echo" else "reverb"
                        amt = a["value"].get("send") or 0.6
                        curves.setdefault(c, []).extend([[t - 0.5, 0.0], [t - 0.49, amt], [t + 3, amt], [t + 3.01, 0.0]])
                        for name, v in (a["value"].get("engine") or {}).items():
                            curves[name] = [[0.0, float(v)]]
                    elif a["type"] in ("gate", "flanger", "phaser"):
                        u = a["value"].get("until", a["t_mix"] + 4) - t0 - clip0
                        amt = 1.0 if a["type"] == "gate" else float(a["value"].get("meta") or 0.8)
                        if a["type"] in ("flanger", "phaser") and any(curves.get(o) for o in ("flanger", "phaser")
                                                                      if o != a["type"]):
                            continue  # one of the two per deck
                        curves.setdefault(a["type"], []).extend([[t - 0.01, 0.0], [t, amt], [u, amt], [u + 0.01, 0.0]])
                        if a["type"] == "gate":
                            curves["gate_beats"] = [[0.0, float(a["value"].get("beats_param", 0.25))]]
                    elif a["type"] == "scratch" and a.get("curve"):
                        events.append({"type": "scratch", "rate": [[x - t0 - clip0, v] for x, v in a["curve"]]})
                    elif a["type"] in ("brake", "backspin"):
                        events.append({"type": a["type"], "t": t, "seconds": a["value"].get("seconds", 1.0)})
                    elif a["type"] == "crossfader" and a["value"].get("kind") == "cut":
                        side[l["slug"]] = "right"
                        u = a["value"]["until"] - t0 - clip0
                        xf.extend([[t, 1.0], [t + 0.005, -1.0], [u, -1.0], [u + 0.005, 1.0]])
                for k in curves:
                    curves[k] = sorted([p for p in curves[k] if -5 < p[0] < clip1 - clip0 + 5])
            lay = {"id": l["id"], "song": l["song"], "file": os.path.abspath(f), "stem": l["stem"], "segments": segs,
                   "curves": curves, "pitch": max(-6, min(6, l["pitch"]))}
            ev = [e for e in events if -1 < (e.get("t") if "t" in e else e["rate"][0][0]) < clip1 - clip0]
            for e in ev:
                if e["type"] == "scratch":
                    e["rate"] = [p for p in e["rate"] if -1 < p[0] < clip1 - clip0 + 1]
            ev = [e for e in ev if e["type"] != "scratch" or len(e["rate"]) >= 2]
            if ev:
                lay["events"] = ev
            L.append(lay)
        name = "with_actions" if with_acts else "layers_only"
        sc = {"rate": 44100, "seconds": clip1 - clip0, "layers": L}
        if with_acts:
            for lay in L:
                if side.get(next((l["slug"] for l in layers if l["id"] == lay["id"]), None)):
                    lay["xfader"] = "right"
            if xf:
                sc["crossfader"] = [[0.0, 1.0]] + sorted(p for p in xf if -1 < p[0] < clip1 - clip0 + 1)
            sm = []
            for a in acts:
                t = a["t_mix"] - t0 - clip0
                if a["type"] == "sample" and 0 <= t < clip1 - clip0:
                    f = os.path.join(cfg.get("repo", ""), a["value"]["file"]) if cfg.get("repo") else a["value"]["file"]
                    if os.path.exists(f):
                        sm.append({"file": os.path.abspath(f), "t": round(t, 3), "seconds": a["value"]["seconds"],
                                   "gain": round(float(min(4.0, 10 ** (a["value"]["gain_db"] / 20))), 3)})
            if sm:
                sc["samples"] = sm
        json.dump(sc, open(os.path.join(out, f"{name}.json"), "w"), indent=1)
    print("rebuild scores ->", out)


if __name__ == "__main__":
    cmd = sys.argv[1]
    if cmd == "templates":
        measure_templates(sys.argv[2], sys.argv[3], sys.argv[4])
    elif cmd == "synth":
        synth(sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5]) if len(sys.argv) > 5 else 7, sys.argv[6:],
              os.environ.get("ACT_ONLY"))
    elif cmd == "decode":
        cfg = json.load(open(sys.argv[2]))
        acts, missing, meta = decode(cfg)
        out = {"meta": meta, "stats": stats(acts, meta["seconds"]), "missing": missing,
               "vocabulary": Caps(cfg.get("capabilities")).coverage(), "actions": acts}
        json.dump(out, open(sys.argv[3], "w"), indent=1, default=lambda o: o.item() if hasattr(o, "item") else str(o))
        print(json.dumps(out["stats"], indent=1))
    elif cmd == "eval":
        print(json.dumps(evaluate(sys.argv[2], sys.argv[3]), indent=1))
    elif cmd == "rebuild":
        rebuild(json.load(open(sys.argv[2])), sys.argv[3], sys.argv[4])
