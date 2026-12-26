# assemble.py merge_in.json origdir outdir : merge window decodes into one set score (djsugar.setscore.v0),
# add song facts / played tempo+key / sections / lyrics, and extract transition + in-song moves (moves.json).
import sys, json, os, re, collections, numpy as np, librosa
M = json.load(open(sys.argv[1])); O, OUT = sys.argv[2], sys.argv[3]; os.makedirs(OUT, exist_ok=True)
S, cands, wins, T, tl = M['set'], M['cands'], M['wins'], M['T'], M['tl']
W = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[1])))
STEMS = ['vocals', 'drums', 'bass', 'other']
NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B']
FL = {'Db': 'C#', 'Eb': 'D#', 'Gb': 'F#', 'Ab': 'G#', 'Bb': 'A#'}
def norm_key(k):
    if not k: return None
    m = re.match(r'([A-G][#b]?)\s*(maj|min|m)?', k.strip())
    if not m: return None
    n = FL.get(m[1], m[1]); return n + ('m' if m[2] in ('min', 'm') else '')
def shift_key(k, st):
    if not k: return None
    mi = k.endswith('m'); i = NAMES.index(k.rstrip('m')); return NAMES[(i + int(round(st))) % 12] + ('m' if mi else '')
def sections(y, sr):
    hop = 2048; rms = librosa.feature.rms(y=y, hop_length=hop)[0]; t = librosa.frames_to_time(np.arange(len(rms)), sr=sr, hop_length=hop)
    ch = librosa.feature.chroma_cqt(y=y, sr=sr, hop_length=hop); X = np.vstack([ch, librosa.util.normalize(rms)[None] * 3])
    k = max(4, min(10, int(t[-1] // 20))); b = librosa.segment.agglomerative(X, k); bt = list(t[b]) + [t[-1]]
    E = [rms[b[i]:(b[i + 1] if i + 1 < len(b) else len(rms))].mean() for i in range(len(b))]; med = np.median(E); out = []
    for i in range(len(b)):
        lab = 'intro' if i == 0 else 'outro' if i == len(b) - 1 else ('drop/chorus' if E[i] > med * 1.15 else 'verse/break' if E[i] < med * 0.85 else 'verse')
        out.append({'start': round(float(bt[i]), 1), 'end': round(float(bt[i + 1]), 1), 'label': lab, 'rms_db': round(float(20 * np.log10(E[i] + 1e-9)), 1)})
    return out
def parse_lrc(s):
    out = []
    for l in s.splitlines():
        m = re.match(r'\[(\d+):(\d+(?:\.\d+)?)\](.*)', l)
        if m and m[3].strip(): out.append((int(m[1]) * 60 + float(m[2]), m[3].strip()))
    return out

# ---- merge layers across windows
byc = {c['slug']: c for c in cands}; L = {}
for R in wins:
    for l in R['layers']:
        sl = l['song']['slug']; k = (sl, l['stem'])
        d = L.setdefault(k, {'song': {'artist': byc[sl]['artist'], 'title': byc[sl]['title'], 'slug': sl, 'tracklist_id': byc[sl]['id'], 'source': 'bulk manifest (soundcloud/yt match)'},
                             'stem': l['stem'], 'segments': [], 'eq_t': [], 'eq_v': [], 'z': 0, '_r': []})
        for s in l['segments']: d['segments'].append(dict(s, rate=l['rate'])); d['_r'].append((s['mix_end'] - s['mix_start'], l['rate']))
        d['eq_t'] += l['eq_curve_db']['t']; d['eq_v'] += l['eq_curve_db']['low_mid_high']; d['z'] = max(d['z'], l['confidence_max_z'])
MAJ = np.array([6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88])
MIN = np.array([6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17])
def key_of(y, sr):
    c = librosa.feature.chroma_cqt(y=y, sr=sr).mean(1); best = (-9, None)
    for i in range(12):
        for prof, q in ((MAJ, ''), (MIN, 'm')):
            r = np.corrcoef(np.roll(prof, i), c)[0, 1]
            if r > best[0]: best = (r, NAMES[i] + q)
    return best[1], round(float(best[0]), 2)
# ---- song facts
facts = {}
for sl, c in byc.items():
    if not any(k[0] == sl for k in L): continue
    t = next(x for x in tl if x['id'] == c['id'])
    y, sr = librosa.load(f'{O}/{sl}.wav', sr=22050, mono=True)
    _, bf = librosa.beat.beat_track(y=y, sr=sr); b = librosa.frames_to_time(bf, sr=sr)
    bpm = float(60 / np.median(np.diff(b))) if len(b) > 2 else t.get('bpm')
    r = librosa.feature.rms(y=y, hop_length=22050)[0]
    v, _ = librosa.load(f'{O}/htdemucs/{sl}/vocals.wav', sr=22050, mono=True); vr = 20 * np.log10(librosa.feature.rms(y=v, hop_length=22050)[0] + 1e-9)
    lp = t.get('lyrics'); lrc = None; lsrc = None
    if lp:
        p = os.path.join(W, lp)
        if os.path.exists(p):
            txt = open(p, encoding='utf-8', errors='replace').read(); lrc = parse_lrc(txt) if p.endswith('.lrc') else None
            lsrc = 'lrclib synced' if lrc else 'lrclib plain (untimed)'
    kk, kc = (norm_key(t.get('key')), t.get('key_conf'))
    if not kk: kk, kc = key_of(y[:int(sr * 120)], sr)
    facts[sl] = {'artist': c['artist'], 'title': c['title'], 'duration': round(len(y) / sr, 1), 'bpm': round(bpm, 2) if bpm else None,
                 'bpm_manifest': t.get('bpm'), 'key': kk, 'key_conf': kc, 'genre': t.get('genre'),
                 'match': t.get('match'), 'source_title': t.get('source_title'), 't_start_prior': t['t_start'],
                 'beats': [round(float(x), 2) for x in b], 'downbeats': [round(float(x), 2) for x in b[::4]], 'beat_source': 'librosa',
                 'sections': sections(y, sr), 'loudness_db_1s': [round(float(x), 1) for x in 20 * np.log10(r + 1e-9)],
                 'vocal_present_1s': [int(x > vr.max() - 25) for x in vr], 'lyrics_source': lsrc, '_lrc': lrc}
# ---- finalize layers
layers = []
for (sl, k), d in sorted(L.items(), key=lambda kv: (kv[0][0], STEMS.index(kv[0][1]))):
    F = facts[sl]; rr = sorted(d['_r'], key=lambda x: x[1]); tot = sum(x[0] for x in rr); acc = 0; rate = rr[0][1]
    for du, r_ in rr:
        acc += du
        if acc >= tot / 2: rate = r_; break
    segs = sorted(d['segments'], key=lambda s: s['mix_start'])
    def sec_at(st): return next((x['label'] for x in F['sections'] if x['start'] <= st < x['end']), None)
    for s in segs: s['section_at_entry'] = sec_at(s['song_start']); s['section_at_exit'] = sec_at(s['song_end'])
    o = sorted(zip(d['eq_t'], d['eq_v']), key=lambda x: x[0])
    ly = None
    if k == 'vocals' and F['_lrc']:
        lines = []
        for s in segs:
            for (t_, txt) in F['_lrc']:
                if s['song_start'] <= t_ < s['song_end']: lines.append({'mix_t': round(s['mix_start'] + (t_ - s['song_start']) / s['rate'], 2), 'song_t': round(t_, 2), 'line': txt})
        ly = sorted({(x['mix_t'], x['line']): x for x in lines}.values(), key=lambda x: x['mix_t'])
    st = 12 * np.log2(rate)
    layers.append({'song': d['song'], 'stem': k, 'rate': rate, 'pitch_shift_st': None, 'segments': segs, 'gain_curve_resolution_s': 0.464,
                   'eq_curve_db': {'t': [x[0] for x in o], 'bands_hz': [[0, 300], [300, 3000], [3000, 11025]], 'low_mid_high': [x[1] for x in o]},
                   'played': {'bpm': round(F['bpm'] * rate, 2) if F['bpm'] else None, 'rate': rate, 'key_if_no_keylock': shift_key(F['key'], st),
                              'key_if_keylock': F['key'], 'pitch_shift_st_if_no_keylock': round(float(st), 2)},
                   'lyrics': ly, 'fx': None, 'confidence_max_z': d['z']})
for f in facts.values(): f.pop('_lrc')
# ---- coverage / per-second
per_sec = sorted([p for R in wins for p in R['per_second']], key=lambda p: p['t'])
wd = [R['window'][1] - R['window'][0] for R in wins]
cov = {'energy_explained_total': round(float(np.average([R['coverage'].get('energy_explained_total', 0) for R in wins], weights=wd)), 4) if wins else 0,
       'per_stem': {k: round(float(np.average([R['coverage'].get('per_stem', {}).get(k, 0) for R in wins], weights=wd)), 4) for k in STEMS} if wins else {},
       'seconds_ge50pct': round(float(np.mean([p['explained'] >= 0.5 for p in per_sec])), 4) if per_sec else 0,
       'note': 'duration-weighted mean over decoded transition windows (+-60 s around each tracklist change); rest of mix not decoded'}
la = []
for p in per_sec:
    t = p['t'] + 0.5; la.append(sum(1 for l in layers if any(s['mix_start'] <= t < s['mix_end'] for s in l['segments'])))
ev = sorted([e for R in wins for e in R['residual_events']], key=lambda e: e['start'])
unk = []
for p in per_sec:
    if p['explained'] < 0.2:
        if unk and p['t'] - unk[-1][1] <= 2: unk[-1][1] = p['t'] + 1
        else: unk.append([p['t'], p['t'] + 1])
unk = [u for u in unk if u[1] - u[0] >= 10]
skipped = [{'id': t['id'], 'artist': t['artist'], 'title': t['title'], 't_start_prior': t['t_start'], 'reason': t.get('_skip') or 'did not align'}
           for t in tl if not any(l['song']['tracklist_id'] == t['id'] for l in layers)]
score = {'schema': 'djsugar.setscore.v0', 'set': S['key'], 'set_url': S['set_url'], 'name': S['name'], 'scene': S.get('scene'),
         't0': 0, 'duration': round(T, 2), 'coverage': cov, 'layers': layers, 'per_second': per_sec, 'residual_events': ev,
         'rates': {sl: [R['rates'].get(sl) for R in wins if sl in R['rates']] for sl in byc}, 'song_facts': facts,
         'layers_at_once_1s': la, 'tracklist_not_decoded': skipped,
         'summary': {'songs_decoded': len(facts), 'songs_in_tracklist': len(tl), 'max_layers_at_once': max(la) if la else 0,
                     'mean_songs_at_once': round(float(np.mean([len(p['songs']) for p in per_sec])), 2) if per_sec else 0, 'unknown_regions': unk},
         'method': 'htdemucs (CPU, shifts 1, overlap 0.1) on transition windows +-60 s around tracklist changes; tracklist t_start used as alignment priors (no Shazam); explain-and-subtract decode.py'}
y, sr = librosa.load(f'{os.path.dirname(os.path.abspath(sys.argv[1]))}/mix.wav', sr=11025, mono=True); path = []
for a in range(0, int(len(y) / sr) - 29, 30):
    seg = y[a * sr:(a + 30) * sr]; tempo = float(np.atleast_1d(librosa.beat.beat_track(y=seg, sr=sr)[0])[0])
    path.append({'t': a, 'bpm': round(tempo, 1), 'rms_db': round(float(20 * np.log10(np.sqrt((seg ** 2).mean()) + 1e-9)), 1)})
score['mix_path_30s'] = path
json.dump(score, open(f'{OUT}/score.json', 'w'), indent=0)

import subprocess
subprocess.run([sys.executable, os.path.join(os.path.dirname(os.path.abspath(__file__)), 'moves.py'), f'{OUT}/score.json', OUT], check=True)
