# explain.py score.json [WIN] : does the whole-set decode explain what the DJ does at every moment?
# Per WIN-second window (default 150): energy explained (mean of per_second.explained), share of seconds
# >= 0.5, songs and layers decoded, residual events (unmapped bursts). Then unexplained spans (explained < 0.2
# for >= 10 s), seconds with no decoded song (gaps), and tracklist songs that did not align. Markdown to stdout.
import sys, json, collections
S = json.load(open(sys.argv[1])); WIN = int(sys.argv[2]) if len(sys.argv) > 2 else 150
T = S['duration']; ps = {int(p['t']): p for p in S['per_second']}
def mmss(t): return f'{int(t // 60)}:{int(t % 60):02d}'
ev = collections.Counter(int(e['start'] // WIN) for e in S['residual_events'])
print(f"set {S['set']}  {mmss(T)}  songs decoded {S['summary']['songs_decoded']} of {S['summary']['songs_in_tracklist']} in "
      f"Shazam tracklist; energy explained {S['coverage']['energy_explained_total']:.2f}; seconds >= 50% "
      f"{S['coverage']['seconds_ge50pct']:.2f}; per stem {S['coverage']['per_stem']}\n")
print('| window | decoded s | explained | s >= 0.5 | songs | max layers | residual events |\n|---|---|---|---|---|---|---|')
la = S['layers_at_once_1s']; rows = []
for w in range(0, int(T), WIN):
    sec = [ps[t] for t in range(w, min(int(T), w + WIN)) if t in ps]
    songs = sorted({s if isinstance(s, str) else json.dumps(s) for p in sec for s in p.get('songs', [])})
    ex = sum(p['explained'] for p in sec) / len(sec) if sec else 0
    rows.append((w, len(sec), ex))
    mx = max([la[i] for i, p in enumerate(S['per_second']) if w <= p['t'] < w + WIN] or [0])
    print(f"| {mmss(w)}-{mmss(min(T, w + WIN))} | {len(sec)} | {ex:.2f} | {sum(p['explained'] >= .5 for p in sec) / max(1, len(sec)):.2f} "
          f"| {len(songs)} | {mx} | {ev[w // WIN]} |")
print('\nunexplained spans (explained < 0.2 for >= 10 s):', ', '.join(f'{mmss(a)}-{mmss(b)}' for a, b in S['summary']['unknown_regions']) or 'none')
gaps, cur = [], None
for t in range(int(T)):
    p = ps.get(t); empty = p is None or not p.get('songs')
    if empty and cur is None: cur = t
    if not empty and cur is not None:
        if t - cur >= 10: gaps.append((cur, t))
        cur = None
if cur is not None and T - cur >= 10: gaps.append((cur, T))
print('gaps with no decoded song (>= 10 s):', ', '.join(f'{mmss(a)}-{mmss(b)}' for a, b in gaps) or 'none',
      f'(total {sum(b - a for a, b in gaps) / 60:.1f} min)')
print('tracklist songs not decoded:', '; '.join(f"{t['artist']} - {t['title']} @{mmss(t['t_start_prior'])} ({t['reason']})" for t in S['tracklist_not_decoded']) or 'none')
