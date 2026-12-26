# Fit the set energy arc from whole-mix energy frames (energy_arc.py output) and check it on held-out mixes.
# usage: python -I fit.py <energy_dir> <out.json>
import glob, json, os, sys
import numpy as np

src, out = sys.argv[1], sys.argv[2]
B = 20
curves, tracks = [], []
for p in sorted(glob.glob(os.path.join(src, 'mix*.json'))):
    d = json.load(open(p))
    r = np.array(d['rows'], float)
    if len(r) < 200:  # under ~33 min
        continue
    db, onsets = r[:, 0], r[:, 2]
    keep = db > -60  # gaps and silence at either end
    if keep.sum() < 180:
        continue
    db, onsets = db[keep], onsets[keep]
    z = (db - db.mean()) / (db.std() + 1e-6) + 0.5 * (onsets - onsets.mean()) / (onsets.std() + 1e-6)
    n = len(z)
    c = np.array([np.median(z[n * i // B:n * (i + 1) // B]) for i in range(B)])
    c = (c - c.min()) / (c.max() - c.min() + 1e-6)
    curves.append(c)
    # ~3.5 min (21 frames) windows: the song-sized steps of the set
    w = np.array([np.median(z[i:i + 21]) for i in range(0, n - 20, 21)])
    tracks.append((w - w.min()) / (w.max() - w.min() + 1e-6))
C = np.array(curves)
rng = np.random.default_rng(1)
idx = rng.permutation(len(C))
train, test = C[idx[: len(C) // 2]], C[idx[len(C) // 2:]]
model = np.median(train, 0)
flat = np.full(B, np.median(train))
ramp = np.linspace(train[:, 0].mean(), train[:, -1].mean(), B)
mae = lambda m: float(np.mean(np.abs(test - m)))
# shape scaled per mix (amplitude fit) is what the app does: arc drawn in the session's own range
full = np.median(C, 0)
shape = (full - full.min()) / (full.max() - full.min())
# how long the top quarter of a set is held, in song-sized steps, before a drop of 0.15 or more
runs, dips_after = [], 0
for w in tracks:
    top = np.quantile(w, 0.75)
    run = 0
    for a, b in zip(w[:-1], w[1:]):
        if a >= top:
            run += 1
            if b < a - 0.15:
                runs.append(run); run = 0
        else:
            run = 0
peak_pos = np.argmax(C, 1) / (B - 1)
low_pos = np.argmin(C[:, 2:], 1) + 2
res = {'n_mixes': len(C), 'n_train': len(train), 'n_test': len(test),
       'median_curve': [round(float(x), 3) for x in full],
       'shape_0_1': [round(float(x), 3) for x in shape],
       'p25': [round(float(x), 3) for x in np.percentile(C, 25, 0)],
       'p75': [round(float(x), 3) for x in np.percentile(C, 75, 0)],
       'holdout_mae': {'learned_median': mae(model), 'flat': mae(flat), 'linear_ramp': mae(ramp)},
       'peak_pos_hist_5': np.histogram(peak_pos, 5, (0, 1))[0].tolist(),
       'lowest_after_start_pos_hist_5': np.histogram(low_pos / (B - 1), 5, (0, 1))[0].tolist(),
       'top_run_songs_before_release': {'n': len(runs), 'median': float(np.median(runs)) if runs else None,
                                        'p25': float(np.percentile(runs, 25)) if runs else None,
                                        'p75': float(np.percentile(runs, 75)) if runs else None},
       'start_below_mid_frac': float(np.mean(C[:, 0] < C[:, B // 2])),
       'end_below_peak_by_0.2_frac': float(np.mean(C[:, -1] < C.max(1) - 0.2))}
json.dump(res, open(out, 'w'), indent=1)
print(json.dumps(res, indent=1))
