# Where in a set the well-known tracks sit, and how long each is played, from Raveform alignments.
# usage: python -I track_arc.py <raveform_dir> <out.json>
import json, os, sys
import numpy as np

root, out = sys.argv[1], sys.argv[2]
mixes = {m['id']: m for m in (json.loads(l) for l in open(os.path.join(root, 'mixes.jsonl')))}
plays = {t['id']: t['play_count'] for t in (json.loads(l) for l in open(os.path.join(root, 'tracks.jsonl')))}
B = 10
pos_all, pos_known, played, per_hour = [], [], [[] for _ in range(B)], []
gaps = []
for mid, m in mixes.items():
    p = os.path.join(root, 'alignments', mid + '.align.jsonl')
    if not os.path.exists(p):
        continue
    d = float(m['duration'])
    rows = [json.loads(l) for l in open(p)]
    per_hour.append(m['num_total_tracks'] / (d / 3600))
    known_idx = []
    for i, a in enumerate(sorted(rows, key=lambda a: a['mixin_time_mix'])):
        x = a['mixin_time_mix'] / d
        if not 0 <= x < 1:
            continue
        pos_all.append(x)
        if plays.get(a['track_id'], 1) >= 4:
            pos_known.append(x)
            known_idx.append(i)
        played[min(B - 1, int(x * B))].append((a['mixout_time_mix'] - a['mixin_time_mix']) / 60)
    gaps += list(np.diff(known_idx))
h_all = np.histogram(pos_all, B, (0, 1))[0].astype(float)
h_known = np.histogram(pos_known, B, (0, 1))[0].astype(float)
res = {'n_mix': len(per_hour), 'n_tracks': len(pos_all), 'n_known_tracks(play_count>=4)': len(pos_known),
       'tracks_per_hour_median': float(np.median(per_hour)),
       'known_share_by_pos': [round(float(k / a), 4) for k, a in zip(h_known, h_all)],
       'known_lift_by_pos': [round(float((k / a) / (h_known.sum() / h_all.sum())), 3) for k, a in zip(h_known, h_all)],
       'played_min_median_by_pos': [round(float(np.median(p)), 2) for p in played],
       'songs_between_known_median': float(np.median(gaps)) if gaps else None}
json.dump(res, open(out, 'w'), indent=1)
print(json.dumps(res))
