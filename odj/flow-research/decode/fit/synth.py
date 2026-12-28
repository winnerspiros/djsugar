# synth.py (VM): two-deck transitions with KNOWN programs rendered by the app's engine (flow_sim score), then a
# master chain (drive into a look-ahead limiter, optional bass shelf, mp3 192k), for scoring deckfit's lanes.
# usage: python -I synth.py FLOW_SIM SONGDIR(UnmixDB refsongs, *.excerpt40.mp3 + .txt) OUTDIR N SEED0
import json, os, sys, subprocess, glob
import numpy as np, soundfile as sf
from multiprocessing import Pool

FS_, SONGS, OUT, N, SEED0 = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
os.makedirs(OUT, exist_ok=True)


def songinfo():
    S = []
    for t in sorted(glob.glob(os.path.join(SONGS, '*.excerpt40.txt'))):
        ln = open(t).read().strip().split('\n')[1].split('\t')
        mp = t[:-4] + '.mp3'
        if not os.path.exists(mp): continue
        S.append({'mp3': mp, 'bpm': float(ln[1]), 'cue': float(ln[2]), 'dur': float(ln[8])})
    return S


def wav(mp):
    w = os.path.join(OUT, 'songs', os.path.basename(mp)[:-4] + '.wav')
    if not os.path.exists(w):
        os.makedirs(os.path.dirname(w), exist_ok=True)
        subprocess.run(['ffmpeg', '-v', 'quiet', '-y', '-i', mp, '-ac', '2', '-ar', '44100', w], check=True)
    return w


def limiter(x, sr, drive_db, ceil=0.89, look=0.005, rel=0.08):
    x = x * 10 ** (drive_db / 20)
    a = np.abs(x).max(1)
    L = int(look * sr)
    # look-ahead peak: max over the next L samples
    from scipy.ndimage import maximum_filter1d
    pk = maximum_filter1d(a, size=2 * L + 1, origin=0)
    g = np.minimum(1.0, ceil / np.maximum(pk, 1e-9))
    # release smoothing (attack instant, release exponential)
    out = np.empty_like(g); c = 1.0; k = np.exp(-1.0 / (rel * sr))
    for i in range(len(g)):  # numba-free; fine for 50 s
        c = g[i] if g[i] < c else g[i] + (c - g[i]) * k
        out[i] = c
    return np.clip(x * out[:, None], -1, 1)


def program(rng, S):
    while True:
        a, b = rng.choice(len(S), 2, replace=False); A, B = S[a], S[b]
        if abs(B['bpm'] / A['bpm'] - 1) < 0.08: break
    bpm = A['bpm']; bp = 60 / bpm; rate = bpm / B['bpm']
    grid0 = A['cue']  # A's first downbeat, mix time = A's song time
    ov_beats = int(rng.choice([16, 24, 32]))
    entry_bar = int(np.ceil((10 - grid0) / (4 * bp)))  # >= ~10 s of A alone
    t_in = grid0 + entry_bar * 4 * bp                   # B's first downbeat lands here
    t_out = t_in + ov_beats * bp
    if t_out + 2 * bp > A['dur'] - 0.5: return None
    x_b = t_in - B['cue'] / rate                        # B's song 0 in mix time
    dur = min(x_b + (B['dur'] - 0.3) / rate, t_out + 40)
    if dur - t_out < 12: return None
    gt = {'bpm': bpm, 'rate': rate, 'x_b': x_b, 'grid0': grid0, 't_in': t_in, 't_out': t_out, 'lanes': {}}
    cA = {'gain': [[0, 1.0]]}; cB = {'gain': [[0, 0.0]]}
    fade = rng.random()
    if fade < 0.6:  # linear fades
        cB['gain'] = [[t_in - 0.01, 0.0], [t_in + 8 * bp, 1.0]]
        cA['gain'] = [[t_out - 8 * bp, 1.0], [t_out, 0.0]]
    else:  # B up at once, A cut at t_out
        cB['gain'] = [[t_in - 0.01, 0.0], [t_in, 1.0]]
        cA['gain'] = [[t_out - 0.01, 1.0], [t_out, 0.0]]
    mid = t_in + (ov_beats // 2 // 4) * 4 * bp
    lanes = {}
    if rng.random() < 0.4:  # bass swap at mid: B low cut from entry, swapped in one beat
        cB['eq_low'] = [[0, -26.0], [mid, -26.0], [mid + bp * 0.25, 0.0]]
        cA['eq_low'] = [[mid, 0.0], [mid + bp * 0.25, -26.0]]
        lanes['bass_swap'] = [mid]; lanes['eq_low'] = [('A', mid, t_out), ('B', t_in, mid)]
    elif rng.random() < 0.25:  # A's low cut alone before it goes
        v = float(rng.choice([-12.0, -18.0, -26.0]))
        cA['eq_low'] = [[mid, 0.0], [mid + 2 * bp, v]]; lanes['eq_low'] = [('A', mid, t_out)]
    if rng.random() < 0.3:  # B enters with its highs down, back at mid (or 8 beats on)
        v = float(rng.choice([-12.0, -18.0, -26.0])); back = t_in + 8 * bp
        cB['eq_high'] = [[0, v], [back, v], [back + 2 * bp, 0.0]]; lanes['eq_high'] = [('B', t_in, back)]
    if rng.random() < 0.2:  # A's mids down in the overlap
        v = float(rng.choice([-12.0, -18.0]))
        s = t_in + 4 * bp; cA['eq_mid'] = [[s, 0.0], [s + 2 * bp, v]]; lanes['eq_mid'] = [('A', s, t_out)]
    r = rng.random()
    if r < 0.25:  # A low-pass sweep over 8 beats before it goes
        v = float(np.round(rng.uniform(-0.9, -0.4), 1)); s = t_out - 12 * bp
        cA['filter'] = [[s, 0.0], [s + 8 * bp, v]]; lanes['filter'] = [('A', s + 2 * bp, t_out)]
    elif r < 0.4:  # A high-pass sweep
        v = float(np.round(rng.uniform(0.4, 0.9), 1)); s = t_out - 12 * bp
        cA['filter'] = [[s, 0.0], [s + 8 * bp, v]]; lanes['filter'] = [('A', s + 2 * bp, t_out)]
    elif r < 0.55:  # B high-passed in, opening over 8 beats
        v = float(np.round(rng.uniform(0.5, 0.9), 1))
        cB['filter'] = [[t_in, v], [t_in + 4 * bp, v], [t_in + 12 * bp, 0.0]]; lanes['filter'] = [('B', t_in, t_in + 8 * bp)]
    if rng.random() < 0.35:  # echo out: send on for the last beat, the deck is cut, the tail rings
        eb = float(rng.choice([0.5, 1.0])); fb = float(np.round(rng.uniform(0.4, 0.7), 2))
        cA['echo'] = [[t_out - bp - 0.01, 0.0], [t_out - bp, 0.8]]
        cA['echo_time'] = [[0, eb]]; cA['echo_feedback'] = [[0, fb]]
        cA['gain'] = [[0, 1.0], [t_out - 0.01, 1.0], [t_out, 0.0]] if fade >= 0.6 else cA['gain']
        lanes['echo'] = [('A', t_out, eb, fb)]
    gt['lanes'] = lanes
    gt['curves'] = {'A': cA, 'B': cB}
    sc = {'rate': 44100, 'seconds': dur,
          'layers': [{'id': 'A', 'song': 'A', 'file': wav(A['mp3']), 'stem': 'full', 'segments': [[0.0, 0.0, min(A['dur'] - 0.1, dur), 1.0]], 'curves': cA},
                     {'id': 'B', 'song': 'B', 'file': wav(B['mp3']), 'stem': 'full', 'segments': [[0.0, x_b, dur - x_b, rate]], 'curves': cB}]}
    gt['A'] = A['mp3']; gt['B'] = B['mp3']; gt['dur'] = dur
    gt['master'] = {'drive_db': float(rng.choice([0.0, 4.0, 8.0])), 'bass_shelf_db': float(rng.choice([0.0, 0.0, 4.0]))}
    return sc, gt


def job(i):
    d = os.path.join(OUT, f's{i:04d}')
    if os.path.exists(d + '/mix.mp3'): return i, 'done'
    rng = np.random.default_rng(SEED0 + i)
    S = songinfo()
    for _ in range(20):
        p = program(rng, S)
        if p: break
    if not p: return i, 'noprog'
    sc, gt = p; os.makedirs(d, exist_ok=True)
    json.dump(sc, open(d + '/score.json', 'w')); json.dump(gt, open(d + '/gt.json', 'w'))
    r = subprocess.run([FS_, 'score', '--score', d + '/score.json', '--out', d + '/raw.wav'], capture_output=True, text=True)
    if r.returncode: return i, 'render ' + r.stderr[-300:]
    x, sr = sf.read(d + '/raw.wav', dtype='float32', always_2d=True)
    if gt['master']['bass_shelf_db']:
        from scipy.signal import butter, sosfilt
        sos = butter(2, 150, 'low', fs=sr, output='sos')
        x = x + (10 ** (gt['master']['bass_shelf_db'] / 20) - 1) * sosfilt(sos, x, axis=0)
    x = limiter(x, sr, gt['master']['drive_db'])
    sf.write(d + '/lim.wav', x, sr)
    subprocess.run(['ffmpeg', '-v', 'quiet', '-y', '-i', d + '/lim.wav', '-b:a', '192k', d + '/mix.mp3'], check=True)
    os.remove(d + '/raw.wav'); os.remove(d + '/lim.wav')
    return i, 'ok'


if __name__ == '__main__':
    S = songinfo()
    for s in S: wav(s['mp3'])
    with Pool(int(os.environ.get('NP', os.cpu_count()))) as P:
        for i, st in P.imap_unordered(job, range(N)):
            if st != 'ok': print(i, st, flush=True)
    print('SYNTHDONE', flush=True)
