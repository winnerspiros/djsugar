# unmix_lanes.py (GCP VM): false-alarm rate of the events.py pseudo-action lanes on UnmixDB.
# UnmixDB mixes are beat-synced LINEAR crossfades with no filter, echo, EQ swap or cut, so every bar where a lane
# fires is a false alarm. Features are the same as ev_worker.py (same bands, same stems); the bar grid and the
# B-in / A-out points come from the ground-truth labels, so the lanes are scored on a perfect grid.
# usage: ~/v/bin/python unmix_lanes.py EVENTS_PY OUT.jsonl SETDIR [SETDIR...]  (env STEMS=1 to run htdemucs)
import sys, os, glob, json, re, shutil, subprocess
import numpy as np, librosa
EV, OUT, DIRS = sys.argv[1], sys.argv[2], sys.argv[3:]
src = open(EV).read()
ns = {'st': __import__('statistics'), 'math': __import__('math')}
exec(src[src.index('def pseudo_actions'):src.index('out = open(OUT')], ns)
pseudo_actions = ns['pseudo_actions']
SR = 22050; HALF = 60; STEMS = int(os.environ.get('STEMS', 0)); NCPU = int(os.environ.get("NCPU", os.cpu_count()))
DEMUCS = os.path.expanduser('~/v/bin/demucs')

def db(v): return [None if x is None else round(float(10 * np.log10(x + 1e-10)), 1) for x in v]
def per_bar(t, x, edges, agg=np.mean):
    out = []
    for a, b in zip(edges, edges[1:]):
        m = (t >= a) & (t < b)
        out.append((float(agg(x[m])) if x.ndim == 1 else agg(x[:, m], axis=1).tolist()) if m.any() else None)
    return out

def labels(p):
    L = []
    for l in open(p):
        c = l.rstrip('\n').split('\t')
        if len(c) >= 4: L.append((float(c[0]), float(c[1]), int(c[2]), c[3]))
    return L

def feats(y, edges, sep):
    hop = 512 / SR
    S = np.abs(librosa.stft(y, n_fft=2048, hop_length=512)) ** 2
    fr = librosa.fft_frequencies(sr=SR, n_fft=2048); t = np.arange(S.shape[1]) * hop
    f = {'edges': edges, 'bar0': 0}
    f['lo'] = db(per_bar(t, S[fr < 150].sum(0), edges)); f['mid'] = db(per_bar(t, S[(fr >= 150) & (fr < 4000)].sum(0), edges))
    f['hi'] = db(per_bar(t, S[fr >= 4000].sum(0), edges))
    f['roll'] = [None if v is None else round(v) for v in per_bar(t, librosa.feature.spectral_rolloff(S=np.sqrt(S), sr=SR, roll_percent=0.9)[0], edges)]
    on = librosa.onset.onset_strength(y=y, sr=SR, hop_length=512); n = min(len(on), len(t))
    f['onset_mean'] = per_bar(t[:n], on[:n], edges)
    for s in ('vocals', 'drums', 'bass', 'other'):
        if sep is None: f[s] = [0.0] * (len(edges) - 1); continue
        ys, _ = librosa.load(f'{sep}/{s}.wav', sr=SR, mono=True)
        r2 = librosa.feature.rms(y=ys, hop_length=512)[0] ** 2
        f[s] = db(per_bar(np.arange(len(r2)) * hop, r2, edges))
    return f

out = open(OUT, 'a')
done = {json.loads(l)['mix'] for l in open(OUT)} if os.path.getsize(OUT) else set()
for d in DIRS:
    for lp in sorted(glob.glob(f'{d}/mixes/*.labels.txt')):
        mix = os.path.basename(lp)[:-11]
        if mix in done or not re.search(r'-none-', mix): continue
        if STEMS and '-none-none-' not in mix: continue
        if not os.path.exists(f'{d}/mixes/{mix}.mp3'): continue
        L = labels(lp); bpm = next(float(l.split('\t')[4]) for l in open(lp) if '\tbpm\t' in l)
        y, _ = librosa.load(f'{d}/mixes/{mix}.mp3', sr=SR, mono=True); dur = len(y) / SR
        fin = {k: (a, b) for a, b, k, n in L if n == 'fadein'}; fout = {k: (a, b) for a, b, k, n in L if n == 'fadeout'}
        beat = 60 / bpm; anchor = fin[2][0]
        edges = [anchor + 4 * beat * k for k in range(-int(anchor / (4 * beat)), int((dur - anchor) / (4 * beat)))]
        sep = None
        if STEMS:
            w = os.path.expanduser(f'~/w{os.getpid()}'); shutil.rmtree(w, ignore_errors=True); os.makedirs(w)
            subprocess.run(f'OMP_NUM_THREADS={NCPU} {DEMUCS} -n htdemucs -d cpu --shifts 0 --overlap 0.1 -o {w}/sep {d}/mixes/{mix}.mp3', shell=True, capture_output=True)
            sep = glob.glob(f'{w}/sep/htdemucs/*')[0]
        F = feats(y, edges, sep)
        for a, b in ((1, 2), (2, 3)):
            if a not in fout or b not in fin: continue
            b_in, a_out = fin[b][0], fout[a][1]
            k0 = max(0, next(i for i, e in enumerate(edges) if e >= (b_in + a_out) / 2 - HALF))
            k1 = min(len(edges) - 1, max(i for i, e in enumerate(edges) if e <= (b_in + a_out) / 2 + HALF))
            f = {k: (v[k0:k1 + 1] if k == 'edges' else v[k0:k1]) for k, v in F.items() if k != 'bar0'}; f['bar0'] = 0
            f['beat_rms'] = []
            if len(f['lo']) < 8 or any(v is None for v in f['lo']): continue
            acts, summ = pseudo_actions(f, (a_out - b_in) / (4 * beat), 0, b_in, a_out)
            lanes = {k: sum(1 for x in acts if x[k]) for k in ('cut', 'bass_swap', 'filter_lp', 'filter_hp', 'echo_tail', 'drums_out', 'acapella_like')}
            ab = sum(1 for x in acts if x['role'] == 'AB')
            # the change window as pilot_rows.py reads it: the overlap and 2 bars either side of A's last bar
            last = max((x['bar'] for x in acts if x['role'] != 'B'), default=0)
            near = [x for x in acts if x['role'] == 'AB' or abs(x['bar'] - last) <= 2]
            lanes_near = {k: sum(1 for x in near if x[k]) for k in lanes}
            out.write(json.dumps({'mix': mix, 'tr': a, 'bars': len(acts), 'ab_bars': ab, 'ov_bars': round((a_out - b_in) / (4 * beat), 2),
                                  'stems': bool(STEMS), 'lanes': lanes, 'lanes_near': lanes_near}) + '\n'); out.flush()
