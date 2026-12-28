# synth_place.py (VM): synth.py's known programmes made hard for placement, rendered by flow_sim: a global tempo
# factor g (0.94 / 1 / 1.06; without key lock the pitch moves with it, with key lock it does not), a tempo ride on
# B inside its segment (rate -> rate * (1 + d), |d| <= 1.5 %), and on some renders a 1-bar loop or a cue jump on A
# before B enters. gt.json also holds each deck's segments, so the true song time of every mix frame is known.
# usage: python -I synth_place.py FLOW_SIM SONGDIR OUTDIR N SEED0
import json, os, sys, subprocess
import numpy as np, soundfile as sf
from multiprocessing import Pool
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import synth as SY  # same argv as synth.py

FS_, OUT, N, SEED0 = SY.FS_, SY.OUT, SY.N, SY.SEED0


def scale_curves(c, g):
    return {k: [[p[0] / g, p[1]] for p in v] if k not in ('echo_time', 'echo_feedback') else v for k, v in c.items()}


def job(i):
    d = os.path.join(OUT, f'p{i:04d}')
    if os.path.exists(d + '/mix.mp3'): return i, 'done'
    rng = np.random.default_rng(SEED0 + i); S = SY.songinfo()
    for _ in range(20):
        p = SY.program(rng, S)
        if p: break
    if not p: return i, 'noprog'
    sc, gt = p
    g = float(rng.choice([0.94, 1.0, 1.06])); keylock = bool(rng.random() < 0.5) and g != 1.0
    drift = float(np.round(rng.uniform(-0.015, 0.015), 4))
    bp = 60 / gt['bpm']
    LA, LB = sc['layers']
    durA = [s for s in S if s['mp3'] == gt['A']][0]['dur']; durB = [s for s in S if s['mp3'] == gt['B']][0]['dur']
    # A: segments in the g=1 timeline (song_t0, mix_t0, dur, rate, rate_end), then scaled
    segA = [[0.0, 0.0, LA['segments'][0][2], 1.0, 1.0]]
    jumpk = rng.random()
    t_j = gt['t_in'] - 8 * bp
    if jumpk < 0.25 and t_j > 6:  # loop: one bar played again
        segA = [[0.0, 0.0, t_j, 1.0, 1.0], [t_j - 4 * bp, t_j, min(durA - 0.1 - (t_j - 4 * bp), gt['dur'] - t_j), 1.0, 1.0]]
        jk = 'loop'
    elif jumpk < 0.4 and t_j > 6:  # cue jump forward 4 bars (lands on the grid)
        segA = [[0.0, 0.0, t_j, 1.0, 1.0], [t_j + 16 * bp, t_j, min(durA - 0.1 - (t_j + 16 * bp), gt['dur'] - t_j), 1.0, 1.0]]
        jk = 'cue'
    else:
        jk = None
    b0 = LB['segments'][0]  # [song_t0=0, mix_t0=x_b, dur, rate]
    durb = min(b0[2], (durB - 0.3) / (gt['rate'] * (1 + drift / 2)))
    segB = [[b0[0], b0[1], durb, gt['rate'], gt['rate'] * (1 + drift)]]
    # time scale by g: mix times / g, rates * g
    sA = [[s[0], s[1] / g, s[2] / g, s[3] * g, s[4] * g] for s in segA]
    sB = [[s[0], s[1] / g, s[2] / g, s[3] * g, s[4] * g] for s in segB]
    LA['segments'] = sA; LB['segments'] = sB
    LA['curves'] = scale_curves(LA['curves'], g); LB['curves'] = scale_curves(LB['curves'], g)
    if keylock: LA['pitch'] = 1e-4; LB['pitch'] = 1e-4
    sc['seconds'] = sc['seconds'] / g
    for k in ('t_in', 't_out', 'x_b', 'grid0', 'dur'): gt[k] = gt[k] / g
    gt['bpm'] = gt['bpm'] * g
    def sl(k, x):
        if k == 'bass_swap': return x / g
        if k == 'echo': return [x[0], x[1] / g, x[2], x[3]]
        return [x[0], x[1] / g, x[2] / g]
    gt['lanes'] = {k: [sl(k, x) for x in v] for k, v in gt['lanes'].items()}
    gt['curves'] = {'A': LA['curves'], 'B': LB['curves']}
    gt['segments'] = {'A': sA, 'B': sB}
    gt['place'] = {'g': g, 'keylock': keylock, 'drift': drift, 'jump': jk}
    os.makedirs(d, exist_ok=True)
    json.dump(sc, open(d + '/score.json', 'w')); json.dump(gt, open(d + '/gt.json', 'w'))
    r = subprocess.run([FS_, 'score', '--score', d + '/score.json', '--out', d + '/raw.wav'], capture_output=True, text=True)
    if r.returncode: return i, 'render ' + r.stderr[-300:]
    x, sr = sf.read(d + '/raw.wav', dtype='float32', always_2d=True)
    if gt['master']['bass_shelf_db']:
        from scipy.signal import butter, sosfilt
        sos = butter(2, 150, 'low', fs=sr, output='sos')
        x = x + (10 ** (gt['master']['bass_shelf_db'] / 20) - 1) * sosfilt(sos, x, axis=0)
    x = SY.limiter(x, sr, gt['master']['drive_db'])
    sf.write(d + '/lim.wav', x, sr)
    subprocess.run(['ffmpeg', '-v', 'quiet', '-y', '-i', d + '/lim.wav', '-b:a', '192k', d + '/mix.mp3'], check=True)
    os.remove(d + '/raw.wav'); os.remove(d + '/lim.wav')
    return i, 'ok'


if __name__ == '__main__':
    for s in SY.songinfo(): SY.wav(s['mp3'])
    with Pool(int(os.environ.get('NP', os.cpu_count()))) as P:
        for i, st in P.imap_unordered(job, range(N)):
            if st != 'ok': print(i, st, flush=True)
    print('SYNTHDONE', flush=True)
