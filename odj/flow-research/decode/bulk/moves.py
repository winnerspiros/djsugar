# moves.py score.json outdir : transition + in-song moves from a set score -> outdir/moves.json, report.md
import sys, json, os, numpy as np
score = json.load(open(sys.argv[1])); OUT = sys.argv[2]; os.makedirs(OUT, exist_ok=True)
NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B']
layers, facts, T = score['layers'], score['song_facts'], score['duration']
cov = score['coverage']; path = score.get('mix_path_30s', []); skipped = score['tracklist_not_decoded']
S = {'key': score['set'], 'name': score['name'], 'scene': score.get('scene'), 'set_url': score['set_url']}
tl_n = score['summary']['songs_in_tracklist']
def fold(x, y):
    if not x or not y: return None
    for f in (0.5, 2.0, 1.0):
        pass
    c = min((y * f for f in (0.5, 1.0, 2.0, 2 / 3, 1.5)), key=lambda v: abs(v - x)); return round(c - x, 2)
def cells(l):
    """per-cell arrays: t, band dB (3), total dB."""
    t = np.array(l['eq_curve_db']['t'], float); v = np.array([[(-120 if x is None else x) for x in r] for r in l['eq_curve_db']['low_mid_high']], float)
    if len(t) == 0: return t, v.reshape(0, 3), np.zeros(0)
    tot = 10 * np.log10(np.mean(10 ** (v / 10), 1) + 1e-12); return t, v, tot
def grid(t, x, g, fill=-120.0):
    out = np.full(len(g), fill)
    if len(t) == 0: return out
    i = np.searchsorted(t, g, side='right') - 1; ok = (i >= 0) & (g - t[np.clip(i, 0, None)] < 0.5)
    out[ok] = x[i[ok]]; return out
G1 = np.arange(0, int(T) + 1, 1.0)
dec = np.zeros(len(G1), bool)
for p in score['per_second']:
    i = int(p['t'])
    if 0 <= i < len(dec): dec[i] = True
song = {}
for sl in facts:
    st = {}
    for l in layers:
        if l['song']['slug'] != sl: continue
        t, v, tot = cells(l)
        st[l['stem']] = {'tot': grid(t, tot, G1), 'b': np.stack([grid(t, v[:, i], G1) for i in range(3)], 1), 'layer': l}
    act = np.zeros(len(G1), bool)
    for k, d in st.items(): act |= d['tot'] > -25
    # close gaps <= 8 s, take longest run as body
    idx = np.where(act)[0]
    if len(idx) == 0: continue
    runs = [[idx[0], idx[0]]]
    for i in idx[1:]:
        if i - runs[-1][1] <= 8 or not dec[runs[-1][1] + 1:i].any(): runs[-1][1] = i
        else: runs.append([i, i])
    a, b = max(runs, key=lambda r: r[1] - r[0])
    ref = {k: np.median(d['tot'][a:b + 1][d['tot'][a:b + 1] > -60]) if (d['tot'][a:b + 1] > -60).any() else 0 for k, d in st.items()}
    refb = {k: np.array([np.median(d['b'][a:b + 1, i][d['b'][a:b + 1, i] > -60]) if (d['b'][a:b + 1, i] > -60).any() else 0 for i in range(3)]) for k, d in st.items()}
    lay = next(iter(st.values()))['layer']
    song[sl] = {'st': st, 'a': int(a), 'b': int(b), 'ref': ref, 'refb': refb, 'bpm': lay['played']['bpm'], 'key': lay['played']['key_if_no_keylock'],
                'key_keylock': lay['played']['key_if_keylock'], 'rate': lay['rate'], 'runs': [[int(x), int(y)] for x, y in runs]}
def sec_label(sl, mix_t):
    for l in layers:
        if l['song']['slug'] != sl: continue
        for s in l['segments']:
            if s['mix_start'] <= mix_t <= s['mix_end']:
                stt = s['song_start'] + (mix_t - s['mix_start']) * s['rate']
                return next((x['label'] for x in facts[sl]['sections'] if x['start'] <= stt < x['end']), None), round(stt, 1)
    return None, None
def bars(sec, bpm): return round(sec * (bpm or 120) / 240, 2)
def rel(sl, k, i0, i1):
    d = song[sl]['st'].get(k)
    if d is None: return None
    g = np.clip(d['tot'][i0:i1] - song[sl]['ref'][k], -60, 12); bb = np.clip(d['b'][i0:i1] - song[sl]['refb'][k], -60, 12)
    return {'gain_db': [round(float(x), 1) for x in g], 'low_mid_high_db': [[round(float(x), 1) for x in r] for r in bb]}
def eq_moves(sl, i0, i1, min_len=2):
    """band/filter events relative to the song's own body level."""
    ev = []
    for k, d in song[sl]['st'].items():
        bb = d['b'][i0:i1] - song[sl]['refb'][k]; on = d['tot'][i0:i1] > -40
        lab = []
        for r, o in zip(bb, on):
            lo, mi, hi = r
            if not o: lab.append('muted' if True else None); continue
            if hi < -9 and mi < -6 and lo > -6: lab.append('lowpass')
            elif lo < -9 and mi < -6 and hi > -6: lab.append('highpass')
            elif lo < -10 and mi > -6: lab.append('low_cut')
            elif hi < -10 and mi > -6: lab.append('high_cut')
            elif mi < -10 and lo > -6 and hi > -6: lab.append('mid_cut')
            elif lo > 4 or mi > 4 or hi > 4: lab.append('boost')
            else: lab.append(None)
        j = 0
        while j < len(lab):
            if lab[j] is None: j += 1; continue
            e = j
            while e + 1 < len(lab) and lab[e + 1] == lab[j]: e += 1
            if e - j + 1 >= min_len:
                ev.append({'stem': k, 'move': lab[j], 't0': float(G1[i0 + j]), 't1': float(G1[i0 + e] + 1),
                           'depth_db': round(float(np.min(bb[j:e + 1]) if lab[j] != 'boost' else np.max(bb[j:e + 1])), 1)})
            j = e + 1
    return sorted(ev, key=lambda e: e['t0'])
order = sorted(song, key=lambda s: (facts[s]['t_start_prior'], song[s]['a']))
trans = []
for A, Bs in zip(order, order[1:]):
    a, b = song[A], song[Bs]; ov0, ov1 = b['a'], a['b']; ovs = ov1 - ov0
    w0, w1 = max(0, min(ov0, ov1) - 16), min(len(G1), max(ov0, ov1) + 17)
    ka, kb = a['key'], b['key']
    def ki(k): return None if not k else NAMES.index(k.rstrip('m'))
    dk = None if ki(ka) is None or ki(kb) is None else ((ki(kb) - ki(ka) + 6) % 12) - 6
    swap = None
    if 'bass' in a['st'] and 'bass' in b['st']:
        ga = a['st']['bass']['tot'][w0:w1] - a['ref']['bass']; gb = b['st']['bass']['tot'][w0:w1] - b['ref']['bass']
        da = np.where(ga < -12)[0]; ub = np.where(gb > -6)[0]
        if len(ub): swap = {'b_bass_in_t': float(G1[w0 + ub[0]])}
        if len(da):
            after = [i for i in da if not len(ub) or i >= ub[0] - 8]
            if after: swap = dict(swap or {}, a_bass_out_t=float(G1[w0 + after[0]]))
    ent_lab, ent_st = sec_label(Bs, float(b['a']) + 0.5); ex_lab, ex_st = sec_label(A, float(a['b']) - 0.5)
    trans.append({'from': A, 'to': Bs, 'from_song': f"{facts[A]['artist']} - {facts[A]['title']}", 'to_song': f"{facts[Bs]['artist']} - {facts[Bs]['title']}",
                  'overlap_s': float(ovs), 'undecoded_between': bool(ovs < 0 and not dec[max(0, ov1):max(0, ov0)].all()), 'overlap_bars': bars(ovs, b['bpm']) if ovs > 0 else 0, 'gap_s': float(-ovs) if ovs < 0 else 0,
                  'kind': 'blend' if ovs >= 8 else 'quick' if ovs > 0 else 'cut/gap',
                  'mix_t_in': float(ov0), 'mix_t_out': float(ov1),
                  'entry': {'section': ent_lab, 'song_t': ent_st}, 'exit': {'section': ex_lab, 'song_t': ex_st},
                  'tempo': {'from_bpm': a['bpm'], 'to_bpm': b['bpm'], 'from_rate': a['rate'], 'to_rate': b['rate'],
                            'delta_bpm': fold(a['bpm'], b['bpm'])},
                  'key': {'from': ka, 'to': kb, 'delta_st': dk, 'from_keylock': a['key_keylock'], 'to_keylock': b['key_keylock']},
                  'bass_swap': swap,
                  'curves_1s': {'t0': float(G1[w0]), 'from': {k: rel(A, k, w0, w1) for k in a['st']}, 'to': {k: rel(Bs, k, w0, w1) for k in b['st']}},
                  'eq_moves': {'from': eq_moves(A, w0, w1), 'to': eq_moves(Bs, w0, w1)}})
insong = []
tr_spans = [(min(t['mix_t_in'], t['mix_t_out']) - 16, max(t['mix_t_in'], t['mix_t_out']) + 16) for t in trans]
for sl in order:
    s = song[sl]; jumps = []
    for l in layers:
        if l['song']['slug'] != sl: continue
        sg = l['segments']
        for p, q in zip(sg, sg[1:]):
            if q['mix_start'] - p['mix_end'] < 1.0:
                d = q['song_start'] - (p['song_end'] + (q['mix_start'] - p['mix_end']) * p['rate'])
                if abs(d) > 1.0: jumps.append({'stem': l['stem'], 'mix_t': q['mix_start'], 'song_from': p['song_end'], 'song_to': q['song_start'],
                                               'kind': 'loop/back' if d < 0 else 'skip/forward', 'jump_s': round(d, 2), 'jump_bars': bars(abs(d), facts[sl]['bpm'])})
    ev = [e for e in eq_moves(sl, s['a'], s['b'] + 1) if not any(x0 <= e['t0'] <= x1 for x0, x1 in tr_spans)]
    mutes = [e for e in ev if e['move'] == 'muted']
    insong.append({'song': sl, 'name': f"{facts[sl]['artist']} - {facts[sl]['title']}", 'mix_t0': s['a'], 'mix_t1': s['b'] + 1,
                   'played_s': s['b'] + 1 - s['a'], 'played_bars': bars(s['b'] + 1 - s['a'], s['bpm']), 'bpm': s['bpm'], 'rate': s['rate'], 'key': s['key'],
                   'song_t_in': sec_label(sl, s['a'] + 0.5)[1], 'song_t_out': sec_label(sl, s['b'] - 0.5)[1],
                   'section_in': sec_label(sl, s['a'] + 0.5)[0], 'section_out': sec_label(sl, s['b'] - 0.5)[0], 'song_duration': facts[sl]['duration'],
                   'jumps': jumps, 'stem_mutes': mutes, 'eq_moves': [e for e in ev if e['move'] != 'muted'],
                   'stems_present': {k: round(float(np.mean(d['tot'][s['a']:s['b'] + 1] > -25)), 2) for k, d in s['st'].items()}})
mv = {'schema': 'djsugar.bulkmoves.v0', 'set': S['key'], 'name': S['name'], 'scene': S.get('scene'), 'duration': round(T, 1),
      'coverage': cov['energy_explained_total'], 'seconds_ge50pct': cov['seconds_ge50pct'], 'songs_decoded': len(facts), 'songs_in_tracklist': tl_n,
      'mix_path_30s': path, 'transitions': trans, 'in_song': insong}
json.dump(mv, open(f'{OUT}/moves.json', 'w'))
rep = [f"# {S['name']}\n", f"set: {S['set_url']}  duration {T / 60:.1f} min", f"coverage (energy explained): {cov['energy_explained_total']:.3f}, seconds >=50%: {cov['seconds_ge50pct']:.3f}",
       f"songs decoded {len(facts)}/{tl_n}\n", '## Transitions', '| from | to | overlap s | bars | entry | exit | dBPM | dkey st | bass swap |', '|---|---|---|---|---|---|---|---|---|']
for t in trans:
    rep.append(f"| {t['from_song'][:30]} | {t['to_song'][:30]} | {t['overlap_s']:.0f} | {t['overlap_bars']} | {t['entry']['section']} | {t['exit']['section']} | {t['tempo']['delta_bpm']} | {t['key']['delta_st']} | {'y' if t['bass_swap'] else ''} |")
rep += ['\n## Not decoded'] + [f"- {x['artist']} - {x['title']} ({x['reason']})" for x in skipped]
open(f'{OUT}/report.md', 'w', encoding='ascii', errors='replace').write('\n'.join(rep) + '\n')
print(json.dumps({'cov': cov, 'songs': len(facts), 'trans': len(trans)}))
