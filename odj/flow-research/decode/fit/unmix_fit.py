# unmix_fit.py (VM): deckfit on every UnmixDB transition (ground truth: beat-synced linear fades, master effect
# none / bass boost / compressor / distortion, time-stretched), curves to OUT.jsonl; lane_eval.py counts lanes.
# usage: python -I unmix_fit.py OUT.jsonl MIX.mp3 [MIX.mp3 ...]
import sys, os, json, zlib
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F
import align as AL, dtwplace as DP
PLACE = os.environ.get('PLACE', '')  # '' labels, 'eval' labels + placement scores, 'dtw' decode on dtw placement

OUT = sys.argv[1]; MIXES = sys.argv[2:]
eq, fl = F.templates()


def labels(p):
    L = {}
    for l in open(p):
        c = l.rstrip('\n').split('\t')
        if len(c) < 4: continue
        t0, t1, k, lab = float(c[0]), float(c[1]), int(c[2]), c[3]
        L.setdefault(k, {})[lab] = (t0, t1, c[4].strip('"') if len(c) > 4 else '')
    return L


done = set()
if os.path.exists(OUT):
    done = {(json.loads(l)['mix'], json.loads(l)['tr']) for l in open(OUT)}
o = open(OUT, 'a')
for mp in MIXES:
    mix = os.path.basename(mp)[:-4]; d = os.path.dirname(os.path.dirname(mp))
    L = labels(mp[:-4] + '.labels.txt')
    bpm = float(L[1]['bpm'][2]); bp = 60 / bpm
    y = F.load(mp); M = F.stft_pow(y); T = M.shape[1]; tm = np.arange(T) / F.FPS
    songs = {}
    for k in (1, 2, 3):
        songs[k] = F.stft_pow(F.load(os.path.join(d, 'refsongs', L[k]['start'][2])))
    for a, b in ((1, 2), (2, 3)):
        if (mix, a) in done: continue
        fo0, fo1 = L[a]['fadeout'][:2]; fi0, fi1 = L[b]['fadein'][:2]
        w0 = max(L[a]['fadein'][1] if a == 1 else L[a]['fadein'][1], fo0 - 16 * bp)
        w1 = min(L[b]['fadeout'][0] if 'fadeout' in L[b] else tm[-1], fi1 + 16 * bp, L[a]['stop'][0] + 16 * bp)
        if b + 1 in L: w1 = min(w1, L[b + 1]['start'][0])
        k0 = int(np.ceil(w0 / bp)); k1 = int(np.floor(w1 / bp))
        beats = np.round(np.arange(k0, k1 + 1) * bp * F.FPS).astype(int)
        beats = beats[beats < T]
        sl = slice(beats[0], beats[-1]); bb = beats - beats[0]
        decks = {}
        pinfo = {}
        for nm, k in (('A', a), ('B', b)):
            st = (tm[sl] - L[k]['start'][0]) * float(L[k]['speed'][2])
            decks[nm] = (songs[k], st)
            if PLACE:  # realistic placement: the aligner's prior (offset U(-1,1) s, rate 0.4 % off), old vs dtw
                rng = np.random.default_rng(zlib.crc32(f"{mix}{a}{nm}".encode())); rr = float(L[k]['speed'][2]) * (1 + rng.normal(0, 0.004))
                ts = tm[sl]; fin = (st >= 0) & (st < songs[k].shape[1] / F.FPS)
                c = np.where(fin)[0][len(np.where(fin)[0]) // 2]
                prior = st[c] + rng.uniform(-1, 1) + (ts - ts[c]) * rr
                aud = np.zeros(len(ts), bool)
                if nm == 'A': aud[:max(bb[min(max(2, int((fo0 - k0 * bp) / bp) - 1), len(bb) - 1)], 50)] = True
                else: aud[bb[min(int(np.ceil((max(fi1, fo1) - k0 * bp) / bp)) + 1, len(bb) - 1)]:] = True
                s_, p_, _ = AL.coarse(M[:, sl], songs[k], prior, aud, rr)
                st_o = prior - s_ / F.FPS * rr
                X, okx = F.place(songs[k], st_o, p_); sh, _ = F.refine_offset(M[:, sl], X, okx); st_o = np.roll(st_o, sh)
                st_n, p_n, inf = DP.place(M[:, sl], songs[k], rr, prior, aud)
                def met(sx, px):
                    m = aud & fin; e = np.abs(sx[m] - st[m]); Xp, okp = F.place(songs[k], sx, px)
                    return {'med_ms': round(float(np.median(e)) * 1000, 1), 'p25': round(float((e < 0.025).mean()), 3),
                            'p100': round(float((e < 0.1).mean()), 3), 'corr': round(DP.flux_corr(M[:, sl], Xp, okp & aud), 3)}
                pinfo[nm] = {'old': met(st_o, p_), 'new': met(st_n, p_n), 'pitch_true': 1.0, 'pitch_old': p_, 'pitch_new': p_n}
                if PLACE == 'dtw': decks[nm] = (songs[k], st_n, p_n)
        nbeat = len(bb) - 1
        jA1 = int((fo0 - k0 * bp) / bp) - 1; jB0 = int(np.ceil((max(fi1, fo1) - k0 * bp) / bp)) + 1
        solo = {'A': (0, max(2, jA1)), 'B': (min(jB0, nbeat - 2), nbeat)}
        try:
            dec = F.decode_transition(M[:, sl], decks, bb, eq, fl, solo, refine=PLACE != 'dtw')
        except Exception as e:
            print('ERR', mix, a, e, flush=True); continue
        gone = min(nbeat - 1, int(np.ceil((fo1 - k0 * bp) / bp)))
        Xs, G = dec.pop('_Xs'), dec.pop('_G')
        ech = F.echo_test(M[:, sl], Xs, G, bb, 0, 1, gone, bp * F.FPS, other_solo=(max(solo['B'][0], gone + 8), nbeat)); ech['beat'] = gone
        ech.update(F.echo_test2(M[:, sl], Xs, G, bb, 0, 1, gone, bp * F.FPS))
        ov = (int((fi0 - k0 * bp) / bp), gone)
        o.write(json.dumps({'mix': mix, 'tr': a, 'bpm': bpm, 'span': [max(0, ov[0] - 8), min(nbeat, ov[1] + 8)],
                            'overlap': ov, 'solo': solo, 'echo': ech, 'place': pinfo, **dec}) + '\n'); o.flush()
        print('ok', mix, a, nbeat, dec['shift_frames'], flush=True)
