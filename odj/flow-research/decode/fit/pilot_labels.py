# pilot_labels.py: the pilot re-decode (gs://.../events/fit/*.json, pilot_fit.py with DTW placement) -> labels.
# Per change: placement quality (the DTW flux corr of both decks on their solo stretches), the learned lane reader's
# firings (lane_learn.py models, gated P >= 0.8 / FA <= 0.05), the overlap read off the decoded faders, a technique
# (cut / fade / eq_blend / filter / echo) and per-bar moves for C: per deck and bar (4 beats from B's entry), the
# dominant control change vs the previous bar (fader 6 dB, EQ 9 dB, filter 0.3; EQ and filter moves only on decks
# whose lane the reader fired, so they carry its precision), its direction and size.
# usage: python pilot_labels.py FITDIR LANEMODELS EVENTS.jsonl.gz OUT.jsonl
import json, os, sys, glob, gzip, pickle, math
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lane_learn as LL

FITD, MD, EV, OUT = sys.argv[1:5]
MODELS = {k: pickle.load(open(f'{MD}/{k}.pkl', 'rb')) for k in LL.LANES if os.path.exists(f'{MD}/{k}.pkl')}
EVS = {}
for l in gzip.open(EV):
    r = json.loads(l); EVS[r['id']] = r
TECH = ['cut', 'fade', 'eq_blend', 'filter', 'echo']
MOVES = ['none', 'fader_up', 'fader_down', 'low_up', 'low_down', 'mid_up', 'mid_down', 'high_up', 'high_down',
         'filter_on', 'filter_off']
STEP = {'fader': 6.0, 'low': 9.0, 'mid': 9.0, 'high': 9.0, 'filter': 0.3}


def fired(rec):
    out = {}
    rs = LL.rows(rec)
    for k, m in MODELS.items():
        p = m['model'].predict_proba(np.array([[f[x] for x in m['keys']] for _, f in rs[k]]))[:, 1]
        out[k] = sorted({d for (d, _), q in zip(rs[k], p) if q >= m['th']})
    return out


def entry_beat(cur, lo=-12.0):
    for j in range(1, len(cur) - 2):
        if all(c is not None and c['fader_db'] > lo for c in cur[j:j + 2]) and (cur[j - 1] is None or cur[j - 1]['fader_db'] <= lo):
            return j
    return None


def bar_vals(cur, j0, j1):
    cs = [c for c in cur[max(0, j0):j1] if c is not None and c['conf'] >= 0.2]
    if not cs: return None
    return {k: float(np.median([c[k if k != 'fader' else 'fader_db'] for c in cs])) for k in STEP}


def label_window(mid, i, w):
    al = w.get('align', {})
    q = min(al.get('A', {}).get('dtw_corr', -1) or -1, al.get('B', {}).get('dtw_corr', -1) or -1)
    fl = fired(w)
    A, B = w['decks']['A'], w['decks']['B']
    jb = entry_beat(B)
    gone = (w.get('echo') or {}).get('gone') or w['overlap'][1]
    if jb is None: jb = w['overlap'][0]
    ov = gone - jb
    lanes_any = {k for k, v in fl.items() if v}
    if 'echo' in lanes_any and ov <= 16: tech = 'echo'
    elif ov < 4: tech = 'cut'
    elif 'A' in fl.get('filter', []) or 'B' in fl.get('filter', []): tech = 'filter'
    elif lanes_any & {'eq_low', 'eq_mid', 'eq_high', 'bass_swap'}: tech = 'eq_blend'
    else: tech = 'fade'
    bars = []
    sdb = w.get('song_db', {})
    for d, cur in (('A', A), ('B', B)):
        ok_ctrl = {'fader'} | {b for b in ('low', 'mid', 'high') if d in fl.get('eq_' + b, []) or 'AB' in fl.get('bass_swap', []) and b == 'low'}
        if d in fl.get('filter', []): ok_ctrl.add('filter')
        prev = None
        k0 = -((jb - w['span'][0]) // 4)
        for k in range(k0, (w['span'][1] - jb) // 4 + 1):
            j0 = jb + 4 * k; j1 = j0 + 4
            v = bar_vals(cur, j0, j1)
            sd = [s for s in sdb.get(d, [])[max(0, j0):j1]]
            row = {'deck': d, 'bar': k, 'mask': v is None or prev is None,
                   'song_db': [round(float(np.mean([x[g] for x in sd])), 1) for g in range(3)] if sd else None}
            if v is not None and prev is not None:
                best, mv, amt = 1.0, 'none', 0.0
                for c in STEP:
                    if c not in ok_ctrl: continue
                    dv = v[c] - prev[c]; z = abs(dv) / STEP[c]
                    if z >= best:
                        best = z; amt = round(dv, 2)
                        if c == 'filter': mv = 'filter_on' if abs(v[c]) > abs(prev[c]) else 'filter_off'
                        else: mv = f'{c}_{"up" if dv > 0 else "down"}'
                row.update({'move': mv, 'amount': amt})
            bars.append(row)
            if v is not None: prev = v
    ev = EVS.get(f'{mid}:{int(i):03d}')
    return {'mix': mid, 'i': int(i), 'q': round(float(q), 3), 'tech': tech, 'ov_beats': int(ov), 'fired': fl,
            'bars': bars, 'ev_id': ev['id'] if ev else None, 'dj': ev['dj'] if ev else None,
            'split': ev['split'] if ev else None}


if __name__ == '__main__':
    n = 0
    with open(OUT, 'w') as o:
        for p in sorted(glob.glob(FITD + '/*.json')):
            d = json.load(open(p))
            for i, w in d['windows'].items():
                if 'error' in w: continue
                try: r = label_window(d['mix_id'], i, w)
                except Exception as e: print('ERR', p, i, repr(e)[:200]); continue
                o.write(json.dumps(r) + '\n'); n += 1
    print('rows', n)
