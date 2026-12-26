# Tempo trajectory over set position from Raveform mix beat grids.
# usage: python -I tempo_arc.py <raveform_dir> <out.json>
import json, sys, os
import numpy as np

root, out = sys.argv[1], sys.argv[2]
mixes = [json.loads(l) for l in open(os.path.join(root, 'mixes.jsonl'))]
B = 20
C, D, per_mix = [], [], {}
for m in mixes:
    p = os.path.join(root, 'beats/mixes', m['id'] + '.beat.json')
    if not os.path.exists(p):
        continue
    b = np.array(json.load(open(p))['beats'])
    if len(b) < 500:
        continue
    d = float(m['duration'])
    c = []
    for i in range(B):
        sel = np.where((b >= d * i / B) & (b < d * (i + 1) / B))[0]
        if len(sel) < 40:
            c.append(np.nan); continue
        ibi = np.diff(b[sel])
        ok = np.abs(ibi - np.median(ibi)) < 0.05
        if ok.sum() < 30:
            c.append(np.nan); continue
        bpm = 60 / float(np.mean(ibi[ok]))
        while bpm < 70: bpm *= 2
        while bpm > 185: bpm /= 2
        c.append(bpm)
    c = np.array(c)
    if np.isnan(c).sum() > 3:
        continue
    C.append(c); D.append(d)
    per_mix[m['id']] = [round(float(x), 2) for x in c]
C = np.array(C); D = np.array(D)
med = np.nanmedian(C, 1, keepdims=True)
R = C - med
sane = np.nanmax(np.abs(R), 1) < 25
R = R[sane]; Cs = C[sane]; Ds = D[sane]
first, last = np.nanmean(Cs[:, :3], 1), np.nanmean(Cs[:, -3:], 1)
peak_pos = np.nanargmax(np.nan_to_num(R, nan=-99), 1) / (B - 1)
r = lambda a: [round(float(x), 2) for x in a]
res = {'n_mixes': int(len(C)), 'n_sane': int(sane.sum()), 'bins': B,
       'duration_min_median': float(np.median(Ds) / 60),
       'bpm_rel_mean_by_pos': r(np.nanmean(R, 0)),
       'bpm_rel_median_by_pos': r(np.nanmedian(R, 0)),
       'bpm_rel_p25': r(np.nanpercentile(R, 25, 0)),
       'bpm_rel_p75': r(np.nanpercentile(R, 75, 0)),
       'frac_end_faster_by_1bpm': float(np.mean(last > first + 1)),
       'frac_end_slower_by_1bpm': float(np.mean(last < first - 1)),
       'bin_step_abs_median': float(np.nanmedian(np.abs(np.diff(Cs, 1, 1)))),
       'bin_step_abs_p90': float(np.nanpercentile(np.abs(np.diff(Cs, 1, 1)), 90)),
       'set_bpm_spread_p50': float(np.median(np.nanmax(Cs, 1) - np.nanmin(Cs, 1))),
       'peak_tempo_pos_hist': np.histogram(peak_pos, 5, (0, 1))[0].tolist(),
       }
for lo, hi in [(0, 75), (75, 130), (130, 1000)]:
    s = (Ds / 60 >= lo) & (Ds / 60 < hi)
    res[f'n_{lo}_{hi}min'] = int(s.sum())
    if s.sum() > 20:
        res[f'bpm_rel_mean_{lo}_{hi}min'] = r(np.nanmean(R[s], 0))
json.dump(res, open(out, 'w'), indent=1)
json.dump(per_mix, open(out.replace('.json', '_per_mix.json'), 'w'))
print(json.dumps(res))
