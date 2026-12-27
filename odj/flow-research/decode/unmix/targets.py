# targets.py results.jsonl calib.json out.jsonl : per-bar action targets from decoded UnmixDB mixes.
# One row per (mix, bar): bar start (s), per deck (track slot 0..2) amplitude gain at the bar start and its
# slope over the bar (fader / volume lane), playback rate (tempo lane), cue-in bar flags, the mix's effect
# class and time-scale mode, and per-lane confidence from report.py's calibration (hit rate in the
# alignment-score quantile of that track). Bars follow the seed tempo from the first decoded downbeat.
import sys, json, numpy as np
R = [json.loads(l) for l in open(sys.argv[1])]
C = json.load(open(sys.argv[2]))
def conf(lane, s):
    q, h = C[lane]['score_q'], C[lane]['hit_rate']
    return round(h[min(3, max(0, int(np.searchsorted(q, s, side='right')) - 1))], 3)
n = 0
with open(sys.argv[3], 'w') as fo:
    for o in R:
        tr = o['tracks']; bpm = tr[0]['bpm'] or 120; bar = 240.0 / bpm
        g = np.array([t['gain_curve'] for t in tr]); fps = 4.0; dur = g.shape[1] / fps
        t0 = tr[0]['start_est'] % bar
        for b in range(int((dur - t0) / bar)):
            ts = t0 + b * bar; i0, i1 = int(ts * fps), min(g.shape[1] - 1, int((ts + bar) * fps))
            decks = []
            for k, t in enumerate(tr):
                on = t['start_est'] <= ts + bar
                decks.append({'gain': round(float(g[k, i0]), 3), 'gain_slope': round(float(g[k, i1] - g[k, i0]), 3),
                              'rate': t['rate_est'] if on else None,
                              'cue_in': bool(ts <= t['start_est'] < ts + bar),
                              'conf': {'cue': conf('cue', t['align_score']), 'tempo': conf('tempo', t['align_score']),
                                       'fade': conf('fadein', t['align_score'])}})
            fo.write(json.dumps({'mix': o['mix'], 'bar': b, 't': round(ts, 3), 'bpm': bpm, 'decks': decks,
                                 'fx': C['fx_pred'].get(o['mix']), 'timescale': o['ts_est']}) + '\n'); n += 1
print('bars', n, 'mixes', len(R))
