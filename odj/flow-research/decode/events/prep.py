# prep.py (Oracle, light): build per-mix event jobs from Raveform metadata.
# Usage: python3 -I prep.py RAVEFORM_DIR OUT.jsonl N [--offset K]
# One job per mix: audio url, DJ, genres, beat grid (mix), ordered tracks with alignment spans, and per transition
# the warping path inside +-60 s of the change (loops = repeated track beats, tempo ride = slope).
import json, os, sys, collections, re

R, OUT, N = sys.argv[1], sys.argv[2], int(sys.argv[3])
OFF = int(sys.argv[sys.argv.index('--offset') + 1]) if '--offset' in sys.argv else 0
MIN_MATCH = 0.3
WP = 32 if '--all' in sys.argv else 96

def jl(p):
    for l in open(p):
        if l.strip(): yield json.loads(l)

tracks = {t['id']: t for t in jl(f'{R}/tracks.jsonl')}
segs = {s['id']: s for s in json.load(open(f'{R}/structures/segments.json'))}
ALL = '--all' in sys.argv
mixes = [m for m in jl(f'{R}/mixes.jsonl') if ALL or (m.get('audio_source') == 'soundcloud' and m.get('num_available_transitions', 0) >= 6)]

def dj_of(m):
    for t in m.get('tags') or []:
        k = t['key'].replace('Category:', '')
        if not re.search(r'\(|Radio|Club|Festival|Podcast|Records|Mix|Show|Session', k): return k
    return (m.get('title') or '').split(' - ')[1].split(' @ ')[0].strip() if ' - ' in (m.get('title') or '') else 'unknown'

# one mix per DJ first (equal weighting), best-covered first; round-robin over DJs to fill N
by_dj = collections.defaultdict(list)
for m in mixes: by_dj[dj_of(m)].append(m)
for v in by_dj.values(): v.sort(key=lambda m: -m['num_available_transitions'] * m.get('frac_identified_tracks', 0))
order, rnd = [], 0
while len(order) < OFF + N and any(len(v) > rnd for v in by_dj.values()):
    lvl = [v[rnd] for v in by_dj.values() if len(v) > rnd]
    lvl.sort(key=lambda m: -m['num_available_transitions'] * m.get('frac_identified_tracks', 0))
    order += lvl; rnd += 1
order = order[OFF:OFF + N]

def bpm(dt, db): return 60.0 * db / dt if dt > 20 and db > 16 else None

n = 0
with open(OUT, 'w') as f:
    for m in order:
        ap = f'{R}/alignments/{m["id"]}.align.jsonl'; bp = f'{R}/beats/mixes/{m["id"]}.beat.json'
        if not os.path.exists(ap) or not os.path.exists(bp): continue
        rows = [r for r in jl(ap) if r.get('match_rate', 0) >= MIN_MATCH and r['track_id'] in tracks]
        rows.sort(key=lambda r: r['mixin_time_mix'])
        beats = json.load(open(bp))['beats']
        tl = []
        for r in rows:
            t = tracks[r['track_id']]
            tl.append({'id': r['track_id'], 'title': t['title'], 'duration': t['duration'],
                       'in_mix': r['mixin_time_mix'], 'out_mix': r['mixout_time_mix'],
                       'in_trk': r['mixin_time_track'], 'out_trk': r['mixout_time_track'],
                       'in_beat_mix': r['mixin_beat_mix'], 'out_beat_mix': r['mixout_beat_mix'],
                       'match': round(r['match_rate'], 3),
                       'bpm_trk': bpm(r['mixout_time_track'] - r['mixin_time_track'], r['mixout_beat_track'] - r['mixin_beat_track']),
                       'bpm_mix': bpm(r['mixout_time_mix'] - r['mixin_time_mix'], r['mixout_beat_mix'] - r['mixin_beat_mix']),
                       'struct': [[s['start'], s['end'], s['name']] for s in segs[r['track_id']]['sections']] if r['track_id'] in segs else None,
                       # warping path near both ends only: [track_beat, mix_beat]
                       'wp_head': sorted(r['wp'])[:WP], 'wp_tail': sorted(r['wp'])[-WP:]})
        if len(tl) < 2: continue
        job = {'mix_id': m['id'], 'audio_url': m['audio_url'], 'title': m['title'], 'dj': dj_of(m),
               'genres': m.get('genres') or [], 'duration': m['duration'], 'beats': beats, 'tracks': tl,
               'n_tracklist': m.get('num_total_tracks'), 'audio_source': m.get('audio_source')}
        f.write(json.dumps(job, separators=(',', ':')) + '\n'); n += 1
print('jobs', n, 'djs', len({json.loads(l)['dj'] for l in open(OUT)}))
