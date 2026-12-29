# build_v5.py: jobs_v5.jsonl from (a) Shazam-fingerprinted Greek mixes and (b) YouTube-chapter world mixes.
# Same keys as jobs_v4 (mix_id, audio_url, title, dj, genres, duration, beats, tracks, n_tracklist, audio_source).
# v5 jobs have NO alignment yet: beats=[] and tracks[].in_mix/out_mix are tracklist priors (t_start_is_prior=True);
# the decode VM must beat-track the mix and align/DTW each track before pilot_fit (which reads beats + in/out_mix).
import json, glob, re, sys, collections, unicodedata
V = sys.argv[1]; OUT = sys.argv[2]

GREEK = {  # id: (dj, title-genres)
 '5q0fkD5HSmM': 'Konstantinos Sot', 'NOYx3hhN_98': 'Konstantinos Sot', 'YXLrdWGvrw0': 'Konstantinos Sot',
 'tAendvpGeYk': 'Konstantinos Sot', '-HrCOFXMUx8': 'Konstantinos Sot',
 'rzsdFQJx6P4': 'DJ Ilias Wise', 'dqVnwu8EooM': 'DJ Ilias Wise'}
GREEK_LABEL = {'style': 'crossfade_timing', 'teaches': ['when_to_mix', 'phrase_bar_placement'],
               'not_teaches': ['eq', 'filter', 'loops', 'fx', 'stems'], 'source': 'owner_pick',
               'note': 'mostly plain crossfades on good timings: learn WHEN (phrase/bar placement), not technique'}

def segs_from_hits(h, step, clip, dur):
    # collapse consecutive Shazam hits by track key; tolerate one missed/odd window inside a run
    runs = []
    for x in h:
        if not x['key']: continue
        if runs and runs[-1]['key'] == x['key'] and x['t'] - runs[-1]['last'] <= 2 * step + 1:
            runs[-1]['last'] = x['t']; runs[-1]['n'] += 1
        else:
            runs.append({'key': x['key'], 'first': x['t'], 'last': x['t'], 'n': 1, 'title': f"{x['artist']} - {x['title']}"})
    runs = [r for r in runs if r['n'] >= 2]
    m = []  # merge same key re-appearing right after a short foreign run
    for r in runs:
        if m and m[-1]['key'] == r['key']: m[-1]['last'] = r['last']; m[-1]['n'] += r['n']
        else: m.append(r)
    return m

jobs = []
for p in sorted(glob.glob(f'{V}/shz/*.shz.json')):
    s = json.load(open(p)); vid = s['id']
    meta = json.load(open(f'{V}/gr/{vid}.json'))
    runs = segs_from_hits(s['hits'], s['step'], 12, s['duration'])
    tr = []
    for i, r in enumerate(runs):
        nxt = runs[i + 1]['first'] if i + 1 < len(runs) else s['duration']
        tr.append({'id': f"shazam:{r['key']}", 'title': r['title'], 'duration': None,
                   'in_mix': float(r['first']), 't_start': float(r['first']), 'out_mix': float(max(r['last'] + 12, nxt)),
                   't_start_source': 'shazam_30s', 't_start_is_prior': True, 'n_hits': r['n']})
    jobs.append({'mix_id': f'yt_{vid}', 'audio_url': f'https://www.youtube.com/watch?v={vid}', 'title': meta['title'],
                 'dj': GREEK[vid], 'genres': ['Greek', 'Laiko', 'Kapsoura'], 'duration': s['duration'], 'beats': [],
                 'tracks': tr, 'n_tracklist': len(tr), 'audio_source': 'youtube', 'tracklist_source': 'shazam_fingerprint',
                 'needs_align': True, 'labels': GREEK_LABEL})

BAD = re.compile(r'(?i)(no copyright|\\bncs\\b|monstercat|trap nation|playlist|full album|lyrics|1 hour|8d|bass boosted|slowed|reverb|nightcore|gaming|study|sleep|relax|lofi|karaoke|compilation|best of \\d{4}|best songs|chill|morning|workout|gym)')
GOOD = re.compile(r'(?i)(mix|set|dj|mixtape|live)')
cand = [json.loads(l) for q in sorted(glob.glob(f'{V}/cand*.jsonl')) for l in open(q)]
by_ch = collections.defaultdict(list)
for c in cand:
    c['title'] = unicodedata.normalize('NFKC', c['title'] or '')
    if c['id'] in GREEK or BAD.search(c['title']) or not GOOD.search(c['title'] or ''): continue
    tl = sorted(c['tl'], key=lambda r: r['t'])
    if not 6 <= len(tl) <= 80: continue
    gaps = [b['t'] - a['t'] for a, b in zip(tl, tl[1:])]
    if min(gaps) < 20 or sum(gaps) / len(gaps) > 600: continue
    c['tl'] = tl; by_ch[c['channel_id']].append(c)
world = []
for ch, v in by_ch.items():  # one mix per DJ/channel: most tracks
    world.append(max(v, key=lambda c: len(c['tl'])))
for c in world:
    tl = c['tl']; tr = []
    for i, r in enumerate(tl):
        nxt = tl[i + 1]['t'] if i + 1 < len(tl) else c['duration']
        tr.append({'id': None, 'title': re.sub(r'^\s*\d{1,3}[.)]\s*', '', r['title']), 'duration': None,
                   'in_mix': float(r['t']), 'out_mix': float(nxt), 't_start': float(r['t']), 't_start_source': c['tl_source'], 't_start_is_prior': True})
    jobs.append({'mix_id': f"yt_{c['id']}", 'audio_url': f"https://www.youtube.com/watch?v={c['id']}", 'title': c['title'],
                 'dj': c['channel'], 'genres': [c['genre_q']], 'duration': c['duration'], 'beats': [], 'tracks': tr,
                 'n_tracklist': len(tr), 'audio_source': 'youtube', 'tracklist_source': c['tl_source'], 'needs_align': True})
with open(OUT, 'w') as f:
    for j in jobs: f.write(json.dumps(j, ensure_ascii=False, separators=(',', ':')) + '\n')
cnt = collections.Counter(j['genres'][0] if j['genres'][0] != 'Greek' else 'Greek kapsoura (owner)' for j in jobs)
print(len(jobs), 'jobs', len({j['dj'] for j in jobs}), 'djs'); print(dict(cnt))
