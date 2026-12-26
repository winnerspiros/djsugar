#!/usr/bin/env python3
"""Fill the song stems the decode tar lacks: htdemucs on the fetched song, aligned to the stems that do exist.

  sep_missing.py SCORE.json ORIG_STEMS_DIR SONGS_DIR [ALIAS=SLUG ...]

For every (song, stem) the score plays and ORIG_STEMS_DIR/<slug>/<stem>.flac lacks, the song file from SONGS_DIR
(<slug>.* or an alias's) is separated with htdemucs; when the song already has another stem on disk, the new
separation is shifted to it (onset-envelope cross-correlation) so the time maps still hold. Only missing stems are
written, in the format of the existing ones. Prints one line per song.
"""
import ast
import glob
import json
import os
import subprocess
import sys

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

STEMS = ["vocals", "drums", "bass", "other"]
SR = 22050


def mono(path):
    y, sr = sf.read(path, dtype="float32", always_2d=True)
    y = y.mean(1)
    if sr != SR:
        g = np.gcd(sr, SR)
        y = resample_poly(y, SR // g, sr // g).astype(np.float32)
    return y


def env(y, hop=256):
    n = len(y) // hop
    e = np.sqrt((y[:n * hop].reshape(n, hop) ** 2).mean(1) + 1e-10)
    d = np.maximum(np.diff(np.log(e), prepend=np.log(e[0])), 0)
    return d - d.mean()


def lag(a, b, hop=256, max_s=20.0):
    """Seconds b must be shifted (positive = later) to line up with a."""
    ea, eb = env(a, hop), env(b, hop)
    n = 1 << int(np.ceil(np.log2(len(ea) + len(eb))))
    c = np.fft.irfft(np.fft.rfft(ea, n) * np.conj(np.fft.rfft(eb, n)), n)
    m = int(max_s * SR / hop)
    cand = np.r_[c[:m], c[-m:]]
    lags = np.r_[np.arange(m), np.arange(-m, 0)]
    i = int(np.argmax(cand))
    peak = cand[i] / (np.linalg.norm(ea) * np.linalg.norm(eb) + 1e-9)
    return lags[i] * hop / SR, float(peak)


def main():
    score = json.load(open(sys.argv[1]))
    orig, songs = sys.argv[2], sys.argv[3]
    alias = dict(a.split("=", 1) for a in sys.argv[4:])
    need = {}
    for l in score["layers"]:
        s = l["song"]
        s = ast.literal_eval(s) if isinstance(s, str) else s
        need.setdefault(s["slug"], set()).add(l["stem"])
    work = os.path.abspath("sep_work")
    os.makedirs(work, exist_ok=True)
    for slug, stems in sorted(need.items()):
        d = os.path.join(orig, slug)
        missing = [k for k in STEMS if not os.path.exists(os.path.join(d, k + ".flac"))]
        if not missing:
            continue
        src = glob.glob(os.path.join(songs, alias.get(slug, slug) + ".*"))
        src = [p for p in src if not p.endswith(".info")]
        if not src:
            print(slug, "no song file; still missing", missing)
            continue
        out = os.path.join(work, "htdemucs", os.path.splitext(os.path.basename(src[0]))[0])
        if not os.path.exists(os.path.join(out, "other.wav")):
            subprocess.run([sys.executable, "-m", "demucs", "-n", "htdemucs", "-o", work, src[0]], check=True,
                           capture_output=True)
        have = [k for k in STEMS if os.path.exists(os.path.join(d, k + ".flac"))]
        shift, peak = 0.0, None
        if have:
            sh = [lag(mono(os.path.join(d, k + ".flac")), mono(os.path.join(out, k + ".wav"))) for k in have]
            shift, peak = max(sh, key=lambda x: x[1])
        info = sf.info(os.path.join(d, have[0] + ".flac")) if have else None
        sr_out = info.samplerate if info else SR
        ch_out = info.channels if info else 1
        os.makedirs(d, exist_ok=True)
        for k in missing:
            y, sr = sf.read(os.path.join(out, k + ".wav"), dtype="float32", always_2d=True)
            if sr != sr_out:
                g = np.gcd(sr, sr_out)
                y = resample_poly(y, sr_out // g, sr // g, axis=0).astype(np.float32)
            y = y.mean(1, keepdims=True) if ch_out == 1 else y
            n = int(round(shift * sr_out))
            if n > 0:
                y = np.concatenate([np.zeros((n, y.shape[1]), np.float32), y])
            elif n < 0:
                y = y[-n:]
            sf.write(os.path.join(d, k + ".flac"), y, sr_out, format="FLAC")
        print(json.dumps({"slug": slug, "wrote": missing, "aligned_to": have, "shift_s": round(shift, 3),
                          "peak": None if peak is None else round(peak, 3), "src": os.path.basename(src[0])}))


if __name__ == "__main__":
    main()
