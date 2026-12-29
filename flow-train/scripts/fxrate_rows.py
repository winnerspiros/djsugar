# fxrate_rows.py: one row per decoded seam for the effect-rate model: what the DJ used at the seam (none, a
# filter, or a tail: the echo lane fired) and the seam's context, all of it computable in the app from two songs
# and a plan. usage: python -I fxrate_rows.py PLAB.jsonl EVENTS.jsonl.gz OUT.jsonl
import gzip, json, math, sys

PLAB, EV, OUT = sys.argv[1:4]
GROUPS = [
    ('dnb', ('drum', 'dnb', 'jungle')),
    ('bass', ('dubstep', 'bass', 'trap', 'grime')),
    ('trance', ('trance', 'psy', 'hardstyle')),
    ('techno', ('techno', 'minimal', 'industrial', 'acid')),
    ('house', ('house', 'garage')),
    ('disco', ('disco', 'funk', 'soul', 'nu')),
    ('pop', ('pop', 'hip', 'rap', 'r&b', 'reggae', 'latin', 'greek', 'laiko', 'afro', 'amapiano')),
]


def group(gs):
    for g in gs or []:
        low = g.lower()
        for name, words in GROUPS:
            if any(w in low for w in words):
                return name
    return 'other'


def fold(r):
    # A tempo ratio folded onto its nearest octave, as a log2 distance.
    x = abs(math.log2(max(r, 1e-6)))
    return min(x, abs(x - 1.0))


def sung(ev, ov):
    # Share of the seam's bars with the mix's voice stem heard (-1: no stems for this mix).
    f, b0 = ev.get('f') or {}, ev.get('bar0')
    voc = f.get('vocals')
    if not voc or b0 is None:
        return -1.0
    z = -b0
    span = [v for v in voc[max(0, z - 1):z + max(1, int(ov)) + 1] if v is not None]
    return sum(1 for v in span if v > -30.0) / max(1, len(span))


def level(bars, deck, lo, hi):
    # A deck's own song level (power mean of its three bands, dB) over bars lo..hi from B's entry.
    xs = [b['song_db'] for b in bars if b['deck'] == deck and b['song_db'] and lo <= b['bar'] < hi]
    if not xs:
        return None
    return sum(10 * math.log10(sum(10 ** (d / 10) for d in x)) for x in xs) / len(xs)


def levels(p):
    ov = max(1.0, p['ov_beats'] / 4.0)
    before = level(p['bars'], 'A', -64, 0)
    during = level(p['bars'], 'A', 0, ov)
    b_in = level(p['bars'], 'B', 0, ov)
    dead = (before - during) if before is not None and during is not None else 0.0
    lift = (b_in - before) if before is not None and b_in is not None else 0.0
    return dead, lift


def main():
    evs = {}
    for line in gzip.open(EV):
        r = json.loads(line)
        f = r.get('features') or {}
        w = r.get('window') or {}
        evs[r['id']] = {k: r[k] for k in ('mix_genres', 'A', 'B', 'a_leave', 'b_enter', 'transition', 'context', 'dj')}
        evs[r['id']]['f'] = {'vocals': f.get('vocals'), 'lo': f.get('lo')}
        evs[r['id']]['bar0'] = w.get('bar0')
    n = 0
    with open(OUT, 'w') as o:
        for line in open(PLAB):
            p = json.loads(line)
            ev = evs.get(p.get('ev_id'))
            if ev is None or p['q'] < 0.3:
                continue
            dead, lift = levels(p)
            fired = p['fired']
            if p['tech'] == 'filter':
                y = 'filter'
            elif fired.get('echo'):
                y = 'tail'
            else:
                y = 'none'
            A, B, t = ev['A'], ev['B'], ev['transition']
            ka, kb = (A.get('key_window') or {}), (B.get('key_window') or {})
            keyed = (ka.get('conf') or 0) >= 0.3 and (kb.get('conf') or 0) >= 0.3 and t.get('key_dist_camelot') is not None
            ra, rb = A.get('bpm_track'), B.get('bpm_track')
            row = {
                'y': y, 'dj': p.get('dj') or ev['dj'], 'mix': p['mix'], 'split': p.get('split'),
                'genre': group(ev['mix_genres']),
                'tempo': fold(ra / rb) if ra and rb else 0.0,
                'key': float(t['key_dist_camelot']) if keyed else -1.0,
                'sung': sung(ev, p['ov_beats'] / 4.0), 'dead': dead, 'lift': lift,
                'bars': max(0.0, p['ov_beats'] / 4.0),
                'out': float(ev['a_leave']['blend_start']['share'] or 0.0),
                'in': float(ev['b_enter']['share'] or 0.0),
            }
            o.write(json.dumps(row) + '\n')
            n += 1
    print('rows', n)


main()
