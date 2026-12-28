# place_eval.py (VM): song placement on synth_place.py renders, old (aligner's linear map + coarse +-0.6 s offset
# + deckfit refine) vs dtwplace, against the true song time of every frame (gt segments). A realistic prior: the
# deck's mean rate with 0.4 % error, offset error U(-1, 1) s at the deck's solo stretch. Each placement is then
# decoded (fit_old.json / fit_new.json / fit_true.json next to the render) for the lane scores (synth_eval.py, FITNAME).
# usage: python -I place_eval.py SYNTHDIR OUT.jsonl [N_PROCS]
import json, os, sys, glob
import numpy as np
from multiprocessing import Pool
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F, align as AL, dtwplace as DP

D, OUT = sys.argv[1], sys.argv[2]
eq, fl = F.templates()
_songs = {}


def song(p):
    if p not in _songs: _songs[p] = F.stft_pow(F.load(p))
    return _songs[p]


def true_st(segs, t):
    st = np.full(len(t), np.nan)
    for s0, m0, du, r, re in segs:
        m = (t >= m0) & (t < m0 + du)
        x = t[m] - m0; st[m] = s0 + x * (r + (re - r) * x / (2 * du))
    return st


def gain_at(c, t):
    p = c.get('gain') or [[0, 1.0]]
    return np.interp(t, [q[0] for q in p], [q[1] for q in p])


def metrics(st, truth, aud, M, S, pitch):
    m = aud & np.isfinite(truth) & np.isfinite(st)
    if m.sum() < 50: return None
    e = np.abs(st[m] - truth[m])
    X, ok = F.place(S, np.where(np.isfinite(st), st, -1), pitch)
    return {'med_ms': round(float(np.median(e)) * 1000, 1), 'p25': round(float((e < 0.025).mean()), 3),
            'p100': round(float((e < 0.1).mean()), 3), 'corr': round(DP.flux_corr(M, X, ok & aud), 3)}


def one(d):
    gt = json.load(open(d + '/gt.json')); rng = np.random.default_rng(int(d[-4:]) + 7)
    M = F.stft_pow(F.load(d + '/mix.mp3')); T = M.shape[1]
    bp = 60 / gt['bpm']; k0 = int(np.ceil((1.0 - gt['grid0']) / bp)); k1 = int((gt['dur'] - 1.0 - gt['grid0']) / bp)
    bt = gt['grid0'] + np.arange(k0, k1 + 1) * bp
    beats = np.round(bt * F.FPS).astype(int); beats = beats[beats < T]; bt = bt[:len(beats)]
    sl = slice(beats[0], beats[-1]); bb = beats - beats[0]; Ms = M[:, sl]
    tm = np.arange(beats[0], beats[-1]) / F.FPS
    nbeat = len(bb) - 1
    j_in = int(np.searchsorted(bt, gt['t_in'] - 1e-3)); j_out = int(np.searchsorted(bt, gt['t_out'] - 1e-3))
    solo = {'A': (0, max(2, j_in - 1)), 'B': (min(j_out + 8, nbeat - 4), nbeat)}
    pl = gt['place']; res = {'mix': os.path.basename(d), **pl}
    places = {'old': {}, 'new': {}, 'true': {}}
    for nm in ('A', 'B'):
        S = song(gt[nm]); segs = gt['segments'][nm]
        truth = true_st(segs, tm)
        aud = gain_at(gt['curves'][nm], tm) > 0.5
        sel = np.zeros(len(tm), bool)
        a, b = solo[nm]; sel[bb[a]:bb[min(b, nbeat)]] = True
        fin = np.isfinite(truth)
        # the aligner's prior: mean rate (0.4 % error), offset error at the solo centre
        ok = fin & sel if (fin & sel).sum() > 20 else fin
        rate_true = float(np.mean([(sg[3] + sg[4]) / 2 for sg in segs]))
        rr = rate_true * (1 + rng.normal(0, 0.004))
        c = np.where(ok)[0][len(np.where(ok)[0]) // 2]
        prior = truth[c] + rng.uniform(-1, 1) + (tm - tm[c]) * rr
        true_pitch = 1.0 if pl['keylock'] else rate_true
        # old
        s, pitch_o, _ = AL.coarse(Ms, S, prior, sel, rr)
        st_o = prior - s / F.FPS * rr
        X, okx = F.place(S, st_o, pitch_o); sh, _ = F.refine_offset(Ms, X, okx)
        st_o = np.roll(st_o, sh)
        if sh > 0: st_o[:sh] = np.nan
        elif sh < 0: st_o[sh:] = np.nan
        # new
        st_n, pitch_n, info = DP.place(Ms, S, rr, prior, sel)
        res[nm] = {'old': metrics(st_o, truth, aud, Ms, S, pitch_o), 'new': metrics(st_n, truth, aud, Ms, S, pitch_n),
                   'pitch_true': round(true_pitch, 4), 'pitch_old': pitch_o, 'pitch_new': pitch_n,
                   'jumps': info['jumps'], 'rate_new': round(info['rate'], 4)}
        places['old'][nm] = (S, np.nan_to_num(st_o, nan=-1.0), pitch_o)
        places['new'][nm] = (S, st_n, pitch_n)
        places['true'][nm] = (S, np.nan_to_num(truth, nan=-1.0), true_pitch)
    if os.environ.get('PE_NODEC'): return res
    for k, dk in places.items():
        dec = F.decode_transition(Ms, dk, bb, eq, fl, solo, refine=False)
        Xs, G = dec.pop('_Xs'), dec.pop('_G')
        ech = F.echo_test(Ms, Xs, G, bb, 0, 1, j_out, bp * F.FPS, other_solo=solo['B']); ech['beat'] = j_out
        ech.update(F.echo_test2(Ms, Xs, G, bb, 0, 1, j_out, bp * F.FPS))
        rec = {'mix': os.path.basename(d), 'span': [max(0, j_in - 8), min(nbeat, j_out + 8)], 'overlap': [j_in, j_out],
               'solo': solo, 'echo': ech, 'beat_t': [round(float(x), 3) for x in bt], **dec}
        json.dump(rec, open(f'{d}/fit_{k}.json', 'w'))
    return res


def safe(d):
    try: return one(d)
    except Exception as e: return {'mix': os.path.basename(d), 'error': repr(e)[:300]}


if __name__ == '__main__':
    ds = sorted(x for x in glob.glob(D + '/p*') if os.path.exists(x + '/mix.mp3'))
    with Pool(int(sys.argv[3]) if len(sys.argv) > 3 else os.cpu_count()) as P, open(OUT, 'w') as o:
        for r in P.imap_unordered(safe, ds):
            o.write(json.dumps(r) + '\n'); o.flush()
    print('PLACEDONE', len(ds))
