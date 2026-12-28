# synth_fit.py (VM): deckfit on synth.py's engine renders; writes the curves next to each render (fit.json).
# The decoder gets the programme's grid and song placement with a random +-3 frame error (refine must fix it),
# and the solo stretches as a real decode would guess them (before B enters, 8 beats after A is gone).
# usage: python -I synth_fit.py SYNTHDIR [N_PROCS]
import json, os, sys, glob
import numpy as np
from multiprocessing import Pool
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F
import align as AL

D = sys.argv[1]
eq, fl = F.templates()
_songs = {}


def song(p):
    if p not in _songs: _songs[p] = F.stft_pow(F.load(p))
    return _songs[p]


def one(d):
    o = d + '/fit.json'
    if os.path.exists(o) or not os.path.exists(d + '/mix.mp3'): return
    gt = json.load(open(d + '/gt.json')); rng = np.random.default_rng(abs(hash(d)) % 2 ** 31)
    M = F.stft_pow(F.load(d + '/mix.mp3')); T = M.shape[1]
    bp = 60 / gt['bpm']; k0 = int(np.ceil((1.0 - gt['grid0']) / bp)); k1 = int((gt['dur'] - 1.0 - gt['grid0']) / bp)
    bt = gt['grid0'] + np.arange(k0, k1 + 1) * bp
    beats = np.round(bt * F.FPS).astype(int); beats = beats[beats < T]; bt = bt[:len(beats)]
    sl = slice(beats[0], beats[-1]); bb = beats - beats[0]
    tm = np.arange(beats[0], beats[-1]) / F.FPS
    jit = rng.integers(-3, 4, 2) / F.FPS
    nbeat = len(bb) - 1
    j_in = int(np.searchsorted(bt, gt['t_in'] - 1e-3)); j_out = int(np.searchsorted(bt, gt['t_out'] - 1e-3))
    solo = {'A': (0, max(2, j_in - 1)), 'B': (min(j_out + 8, nbeat - 4), nbeat)}
    stB = (tm - gt['x_b']) * gt['rate'] + jit[1]
    selB = np.zeros(len(tm), bool); selB[bb[solo['B'][0]]:] = True
    s, pitch, _ = AL.coarse(M[:, sl], song(gt['B']), stB, selB, gt['rate'], span=4)
    decks = {'A': (song(gt['A']), tm + jit[0]), 'B': (song(gt['B']), stB - s / F.FPS * gt['rate'], pitch)}
    dec = F.decode_transition(M[:, sl], decks, bb, eq, fl, solo)
    Xs, G = dec.pop('_Xs'), dec.pop('_G')
    ech = F.echo_test(M[:, sl], Xs, G, bb, 0, 1, j_out, bp * F.FPS, other_solo=solo['B']); ech['beat'] = j_out
    ech.update(F.echo_test2(M[:, sl], Xs, G, bb, 0, 1, j_out, bp * F.FPS))
    rec = {'mix': os.path.basename(d), 'span': [max(0, j_in - 8), min(nbeat, j_out + 8)], 'overlap': [j_in, j_out],
           'solo': solo, 'echo': ech, 'beat_t': [round(float(x), 3) for x in bt], **dec}
    json.dump(rec, open(o, 'w'))


if __name__ == '__main__':
    ds = sorted(glob.glob(D + '/s*'))
    with Pool(int(sys.argv[2]) if len(sys.argv) > 2 else os.cpu_count()) as P:
        list(P.imap_unordered(one, ds, chunksize=2))
    print('FITDONE', len(ds))
