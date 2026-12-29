# v5_events.py: the change records pilot_labels.py / c_eval.py key on, for the v5 fits (v5 mixes are not in
# corpus.v0). Per decoded window: id <mix>:<iii>, the DJ, split 'train' (no corpus test split), genre (the job's
# first genre), the mix genres and title, both songs' played-at-native tempo (mix bpm / DTW rate) and
# no_technique for crossfade_timing mixes. Keys and inputs: pair_x() in c_eval.py.
# usage: python -I v5_events.py FITDIR OUT.jsonl.gz
import sys, json, glob, gzip

FITD, OUT = sys.argv[1:3]
n = 0
with gzip.open(OUT, 'wt') as o:
    for p in sorted(glob.glob(FITD + '/*.json')):
        d = json.load(open(p)); v = d.get('v5') or {}
        lab = v.get('labels') or {}
        for i, w in d['windows'].items():
            if 'error' in w: continue
            bpm = (w.get('v5') or {}).get('bpm_mix'); al = w.get('align', {})
            def trk(k):
                r = (al.get(k) or {}).get('dtw_rate') or (al.get(k) or {}).get('rate')
                return {'bpm_track': bpm / r if bpm and r else None}
            o.write(json.dumps({'id': f"{d['mix_id']}:{int(i):03d}", 'dj': v.get('dj'), 'split': 'train',
                                'genre': (v.get('genres') or ['other'])[0], 'mix_genres': v.get('genres'),
                                'mix_title': v.get('title'), 'A': trk('A'), 'B': trk('B'), 'targets_pseudo': [],
                                'transition': {}, 'no_technique': lab.get('style') == 'crossfade_timing'}) + '\n'); n += 1
print('events', n)
