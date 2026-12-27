# events.py (Oracle): build corpus v0 transition records from jobs + VM per-bar features + catalogue facts.
# Usage: python3 -I events.py JOBS.jsonl FEATS_DIR ENRICH.jsonl OUT.jsonl
# Schema: gs://djsugar-flow-recreate/corpus/SCHEMA.md (corpus.v0). Targets are PSEUDO-LABELS inferred from the mix
# audio alone (no per-deck ground truth); each carries its rule name so a model can down-weight them.
import json, sys, os, re, glob, hashlib, math, statistics as st
JOBS, FD, EN, OUT = sys.argv[1:5]
VER = 'corpus.v0'
en = {}
for l in open(EN):
    r = json.loads(l); en[r['id']] = r
FL = {'intro': 'intro', 'verse': 'verse', 'chorus': 'chorus', 'prechorus': 'pre', 'pre-chorus': 'pre', 'bridge': 'bridge',
      'outro': 'outro', 'drop': 'drop', 'breakdown': 'break', 'break': 'break', 'buildup': 'build', 'build': 'build',
      'inst': 'break', 'solo': 'break', 'end': 'outro', 'cooldown': 'break'}
KEYS = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B']
MAJ = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88]
MIN = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17]

def split_of(dj):
    h = int(hashlib.md5(dj.encode()).hexdigest(), 16) % 10
    return 'test' if h == 0 else 'val' if h == 1 else 'train'

def corr(a, b):
    ma, mb = sum(a) / 12, sum(b) / 12
    num = sum((x - ma) * (y - mb) for x, y in zip(a, b))
    den = math.sqrt(sum((x - ma) ** 2 for x in a) * sum((y - mb) ** 2 for y in b)) or 1
    return num / den

def key_of(chs):
    chs = [c for c in chs if c]
    if len(chs) < 2: return None
    m = [sum(c[i] for c in chs) / len(chs) for i in range(12)]
    best = max(((corr(m, P[-k:] + P[:-k]), k, mode) for k in range(12) for P, mode in ((MAJ, 'maj'), (MIN, 'min'))))
    return {'tonic': KEYS[best[1]], 'mode': best[2], 'pc': best[1], 'conf': round(best[0], 2)}

def camelot_dist(a, b):
    if not a or not b: return None
    def cam(k): return ((k['pc'] * 7 + (0 if k['mode'] == 'maj' else 9)) % 12)  # circle-of-fifths index (relative minors share)
    d = abs(cam(a) - cam(b)) % 12
    return min(d, 12 - d) + (0 if a['mode'] == b['mode'] else 0.5)

def sections(t):
    if not t.get('struct'): return None
    out, nch = [], 0
    for s0, s1, nm in t['struct']:
        lab = FL.get(re.sub(r'\d+$', '', nm.lower()).strip(), 'other')
        if lab == 'chorus': nch += 1
        out.append((s0, s1, lab, nch if lab == 'chorus' else None))
    return out

def where(t, x, bpm):
    """Position facts for track time x (seconds)."""
    d = {'t_trk': round(x, 2), 'share': round(x / t['duration'], 4) if t.get('duration') else None}
    S = sections(t)
    if S:
        cur = next((s for s in S if s[0] <= x < s[1]), S[-1] if x >= S[-1][1] else S[0])
        d['section'] = cur[2]; d['chorus_n'] = cur[3]
        d['choruses_before'] = sum(1 for s in S if s[2] == 'chorus' and s[1] <= x)
        nxt = next((s for s in S if s[0] > x), None)
        if nxt and bpm: d['bars_to_next_section'] = round((nxt[0] - x) * bpm / 240, 2); d['next_section'] = nxt[2]
        d['section_source'] = 'raveform_human'
    return d

def lrc_lines(txt):
    L = []
    for line in (txt or '').splitlines():
        m = re.match(r'\[(\d+):(\d+(?:\.\d+)?)\](.*)', line)
        if m: L.append((int(m[1]) * 60 + float(m[2]), m[3].strip()))
    return L

def lyric_at(e, x):
    L = lrc_lines(e.get('lrc')) if e else []
    if not L: return None
    i = max([k for k, (t0, _) in enumerate(L) if t0 <= x] or [-1])
    if i < 0: return {'line': None, 'next_line_in_s': round(L[0][0] - x, 2)}
    t0, w = L[i]; t1 = L[i + 1][0] if i + 1 < len(L) else t0 + 5
    return {'line': w, 'line_start_s': round(x - t0, 2), 'line_left_s': round(t1 - x, 2), 'line_ending': (t1 - x) < 1.5 or not w}

def wp_moves(wp, side):
    """Loops (track beat repeated / jumped back) and tempo ride (slope != 1) from a DTW path [[trk_beat, mix_beat]]."""
    if not wp or len(wp) < 8: return {}
    tb = [p[0] for p in wp]; mb = [p[1] for p in wp]
    back = [(mb[i], tb[i - 1] - tb[i] + 1) for i in range(1, len(tb)) if tb[i] <= tb[i - 1] - 3]
    slope = (tb[-1] - tb[0]) / max(1, mb[-1] - mb[0])
    return {'loop_events': [{'mix_beat': m, 'beats_back': b} for m, b in back[:8]], 'path_slope': round(slope, 3)}

def pseudo_actions(f, ov_bars, a_in, b_in, a_out):
    """Per-bar pseudo targets from mix stems/bands. Bar index k is relative to B's first matched beat (bar 0)."""
    n = len(f['lo']); bars = [f['bar0'] + k for k in range(n)]
    ed = f['edges']
    role = []
    for k in range(n):
        t0 = ed[k]
        role.append('A' if t0 < b_in else ('B' if t0 >= a_out else 'AB'))
    def v(a, k): return a[k] if a[k] is not None else -100.0
    acts = []
    ab = [k for k in range(n) if role[k] == 'AB']
    # bass swap: largest single-bar step in bass stem level inside the overlap with no step in the full mix level
    bs = None
    if len(ab) >= 2:
        steps = [(abs(v(f['bass'], k) - v(f['bass'], k - 1)), k) for k in ab[1:]]
        mx = max(steps)
        if mx[0] >= 4: bs = mx[1]
        base = st.median([v(f['bass'], k) for k in range(n) if role[k] == 'A'] or [0])
        dbl = st.median([v(f['bass'], k) for k in ab]) - base
    else:
        dbl = None
    for k in range(n):
        a = {'bar': bars[k], 'role': role[k], 'mix_db': None, 'cut': False, 'bass_swap': k == bs, 'filter_lp': None,
             'filter_hp': None, 'echo_tail': False, 'acapella_like': False, 'drums_out': False, 'vocal_on': v(f['vocals'], k) > -35}
        a['mix_db'] = round(10 * math.log10(sum(10 ** (v(x, k) / 10) for x in (f['lo'], f['mid'], f['hi'])) + 1e-10), 1)
        if k:
            r0, r1 = f['roll'][k - 1] or 0, f['roll'][k] or 0
            if r0 and r1 and r1 < 0.7 * r0: a['filter_lp'] = 'closing'
            if r0 and r1 and r1 > 1.4 * r0: a['filter_lp'] = 'opening'
            l0, l1 = v(f['lo'], k - 1), v(f['lo'], k)
            if l1 - l0 < -8 and abs(v(f['hi'], k) - v(f['hi'], k - 1)) < 3: a['filter_hp'] = 'closing'
            if l1 - l0 > 8 and abs(v(f['hi'], k) - v(f['hi'], k - 1)) < 3: a['filter_hp'] = 'opening'
            br = f['beat_rms']
            if abs(a['mix_db'] - acts[-1]['mix_db']) > 9 and ov_bars < 1.5: a['cut'] = True
        a['drums_out'] = v(f['drums'], k) < -40 and v(f['other'], k) > -40
        a['acapella_like'] = a['vocal_on'] and v(f['drums'], k) < -40 and v(f['bass'], k) < -40
        acts.append(a)
    # echo tail: after A's matched end, onset_max falls while level decays in >= 2 steps with B not yet loud
    for k in range(1, n):
        if ed[k] >= a_out and ed[k] < a_out + 8 and role[k] != 'AB':
            if (f['onset_mean'][k] or 0) < 0.6 * (f['onset_mean'][k - 1] or 1) and acts[k]['mix_db'] < acts[k - 1]['mix_db'] - 2:
                acts[k]['echo_tail'] = True
    return acts, {'bass_swap_bar': bars[bs] if bs is not None else None, 'bass_doubling_db': None if dbl is None else round(dbl, 1)}

out = open(OUT, 'w'); N = 0
for l in open(JOBS):
    job = json.loads(l); fp = f'{FD}/{job["mix_id"]}.json'
    W = json.load(open(fp))['windows'] if os.path.exists(fp) else {}
    T = job['tracks']; dur = job['duration']; spl = split_of(job['dj'])
    for i in range(len(T) - 1):
        f = W.get(str(i))
        if f and 'error' in f: f = None
        A, Bt = T[i], T[i + 1]; eA, eB = en.get(A['id'], {}), en.get(Bt['id'], {})
        ov_s = A['out_mix'] - Bt['in_mix']; ov_beats = A['out_beat_mix'] - Bt['in_beat_mix']
        bpmA = A['bpm_mix'] or eA.get('bpm'); bpmB = Bt['bpm_mix'] or eB.get('bpm')
        tA_out = A['out_trk']; tA_start = A['in_trk'] + (Bt['in_mix'] - A['in_mix']) * ((A['out_trk'] - A['in_trk']) / max(1e-3, A['out_mix'] - A['in_mix']))
        if f:
            edg = f['edges']
            aonly = [k for k in range(len(f['lo'])) if edg[k] < Bt['in_mix']]; bonly = [k for k in range(len(f['lo'])) if edg[k] >= A['out_mix']]
            kA = key_of([f['chroma'][k] for k in aonly]); kB = key_of([f['chroma'][k] for k in bonly])
            acts, summ = pseudo_actions(f, ov_beats / 4, A['in_mix'], Bt['in_mix'], A['out_mix'])
        else:
            kA = kB = None; acts, summ = [], {}
        e_pre = [a['mix_db'] for a in acts if a['role'] == 'A'][-4:]; e_post = [a['mix_db'] for a in acts if a['role'] == 'B'][:4]
        lift = round(st.mean(e_post) - st.mean(e_pre), 1) if e_pre and e_post else None
        vA = [a['vocal_on'] for a in acts if a['role'] in ('A', 'AB')]; vAB = [a['vocal_on'] for a in acts if a['role'] == 'AB']
        tempo_gap = (A['bpm_trk'] and Bt['bpm_trk'] and round(Bt['bpm_trk'] / A['bpm_trk'] - 1, 4)) or None
        wA = where(A, tA_start, A['bpm_trk']); wA_out = where(A, tA_out, A['bpm_trk'])
        wB = where(Bt, Bt['in_trk'], Bt['bpm_trk'])
        for w, e, x in ((wA, eA, tA_start), (wA_out, eA, tA_out), (wB, eB, Bt['in_trk'])):
            ly = lyric_at(e, x)
            if ly: w['lyric'] = ly
        nb = sum(1 for a in acts if a['bass_swap']); ncut = sum(a['cut'] for a in acts); necho = sum(a['echo_tail'] for a in acts)
        style = None if not f else 'cut' if ov_beats <= 4 or ncut else ('echo_out' if necho else ('bass_swap_blend' if nb else ('long_blend' if ov_beats >= 64 else 'blend')))
        why = []
        if tempo_gap is not None and abs(tempo_gap) > 0.06: why.append('tempo_gap_large')
        if lift is not None: why.append('energy_lift' if lift > 2 else 'energy_drop' if lift < -2 else 'energy_hold')
        if vAB and not any(vAB): why.append('vocal_clash_avoided')
        elif vAB and sum(vAB) > len(vAB) / 2: why.append('vocals_overlap')
        cd = camelot_dist(kA, kB)
        if cd is not None: why.append('key_compatible' if cd <= 1 else 'key_clash')
        if not f: why.append('meta_only')
        if (Bt['in_beat_mix'] % 16) in (0, 1, 15): why.append('phrase_aligned_16_mixgrid')
        mins = (Bt['in_mix'] + A['out_mix']) / 2 / 60
        ctx = {'prev': [{'id': p['id'], 'title': p['title'], 'bpm': p['bpm_trk'], 'genres': en.get(p['id'], {}).get('genres_dz'),
                         'year': en.get(p['id'], {}).get('year')} for p in T[max(0, i - 3):i]],
               'set_min': round(mins, 2), 'set_frac': round(mins * 60 / dur, 4),
               'set_phase': 'warmup' if mins * 60 / dur < 0.25 else 'closing' if mins * 60 / dur > 0.8 else 'peak',
               'track_no': i + 1, 'n_tracks_aligned': len(T),
               'set_bpm_arc': [round(t['bpm_mix'], 1) if t['bpm_mix'] else None for t in T]}
        def side(t, e, k):
            return {'id': t['id'], 'title': t['title'], 'artist': e.get('dz_artist') or e.get('artist'), 'isrc': e.get('isrc'),
                    'year': e.get('year'), 'genres': sorted(set((e.get('genres_dz') or []) + (e.get('tags_mb') or []))),
                    'label': e.get('label'), 'bpm_track': t['bpm_trk'], 'bpm_played': t['bpm_mix'], 'bpm_deezer': e.get('bpm'),
                    'pitch_applied': round(t['bpm_mix'] / t['bpm_trk'] - 1, 4) if t['bpm_mix'] and t['bpm_trk'] else None,
                    'key_window': k, 'duration': t['duration'], 'align_match': t['match'], 'has_struct': bool(t.get('struct')),
                    'has_synced_lyrics': bool(e.get('lrc')), 'instrumental': e.get('instrumental')}
        rec = {'schema': VER, 'id': f'{job["mix_id"]}:{i:03d}', 'split': spl, 'mix_id': job['mix_id'], 'dj': job['dj'],
               'mix_title': job['title'], 'mix_genres': job['genres'], 'source': 'raveform+soundcloud', 'audio_url': job['audio_url'],
               't_change_mix': round((Bt['in_mix'] + A['out_mix']) / 2, 2),
               'A': side(A, eA, kA), 'B': side(Bt, eB, kB),
               'a_leave': {'blend_start': wA, 'gone': wA_out, 'wp': wp_moves(A.get('wp_tail'), 'A')},
               'b_enter': dict(wB, wp=wp_moves(Bt.get('wp_head'), 'B')),
               'transition': {'overlap_s': round(ov_s, 2), 'overlap_bars': round(ov_beats / 4, 2), 'style_pseudo': style,
                              'length_class': 'gap' if ov_s < -1 else 'cut' if ov_beats <= 4 else 'short' if ov_beats <= 32 else 'mid' if ov_beats <= 64 else 'long' if ov_beats <= 128 else 'xlong',
                              'tempo_gap': tempo_gap, 'key_dist_camelot': cd, 'energy_lift_db': lift, **summ},
               'why_pseudo': why, 'context': ctx,
               'tier': 'audio' if f else 'meta',
               'window': {'t0': f['w0'], 't1': f['w1'], 'bar0': f['bar0'], 'bar_edges': f['edges'], 'beat_t': f['beat_t']} if f else None,
               'features': {k: f[k] for k in ('lo', 'mid', 'hi', 'cen', 'roll', 'onset_max', 'onset_mean', 'vocals', 'drums',
                                              'bass', 'other', 'chroma', 'bass_chroma', 'beat_rms', 'vocals_beat') if k in f} if f else None,
               'targets_pseudo': acts or None}
        out.write(json.dumps(rec, separators=(',', ':'), ensure_ascii=True) + '\n'); N += 1
print('records', N)
