# lanes.py: per-beat per-deck control curves (deckfit.decode_transition) -> lane events for one transition.
# A lane fires on a run of >= MINRUN beats past its threshold, with confidence >= CONF and the deck audible.
import numpy as np

P = dict(MINRUN=4, CONF=0.35, LOW=-9.0, MID=-9.0, HIGH=-9.0, FILT=0.3, AUD=-14.0, SWAP_GAP=8,
         ECHO_GAIN=0.15, LR=0.02, ECHO_SHARE=0.03)


def runs(mask, minrun):
    out, s = [], None
    for i, m in enumerate(list(mask) + [False]):
        if m and s is None: s = i
        if not m and s is not None:
            if i - s >= minrun: out.append((s, i))
            s = None
    return out


def lane_masks(cur, p=P):
    n = len(cur)
    def m(f):
        return np.array([c is not None and c['conf'] >= p['CONF'] and c['fader_db'] > p['AUD'] and f(c) for c in cur], bool) if n else np.zeros(0, bool)
    return {'low': m(lambda c: c['low'] <= p['LOW']), 'mid': m(lambda c: c['mid'] <= p['MID']),
            'high': m(lambda c: c['high'] <= p['HIGH']),
            'filter_lp': m(lambda c: c['filter'] <= -p['FILT']), 'filter_hp': m(lambda c: c['filter'] >= p['FILT'])}


def events(dec, A='A', B='B', span=None, p=P, echo=None):
    """span: (j0, j1) beats counted (the overlap +- 2 bars). Returns {lane: [(deck, b0, b1)]}."""
    ev = {k: [] for k in ('eq_low', 'eq_mid', 'eq_high', 'filter', 'bass_swap', 'echo')}
    lm = {}
    for d in (A, B):
        cur = dec['decks'][d]
        j0, j1 = span or (0, len(cur))
        mk = lane_masks(cur, p); lm[d] = mk
        if 'lr' in dec:  # the controls must explain the beat better than neutral faders
            okb = np.array(dec['lr']) >= p['LR']
            for kk in mk: mk[kk] = mk[kk] & okb[:len(mk[kk])]
        for lane, key in (('eq_low', 'low'), ('eq_mid', 'mid'), ('eq_high', 'high')):
            ev[lane] += [(d, a + j0, b + j0) for a, b in runs(mk[key][j0:j1], p['MINRUN'])]
        f = mk['filter_lp'] | mk['filter_hp']
        ev['filter'] += [(d, a + j0, b + j0) for a, b in runs(f[j0:j1], p['MINRUN'])]
    # bass swap: A's low goes while (within SWAP_GAP beats) B's low comes back from a cut, both in the span
    ra = [e for e in ev['eq_low'] if e[0] == A]; rb = [e for e in ev['eq_low'] if e[0] == B]
    for _, a0, a1 in ra:
        for _, b0, b1 in rb:
            if abs(a0 - b1) <= p['SWAP_GAP']:
                ev['bass_swap'].append(('AB', min(a0, b1), max(a0, b1))); break
    if echo and echo.get('gain', 0) >= p['ECHO_GAIN'] and echo.get('share', 0) >= p['ECHO_SHARE']:
        ev['echo'].append((A, echo['beat'], echo['beat'] + 4))
    return ev
