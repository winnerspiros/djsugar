# report.py score_iter.json outdir shz.jsonl : write score.json, report.md, layers.png, previews/
import sys, json, os, collections
import numpy as np
S = json.load(open(sys.argv[1])); od = sys.argv[2]; os.makedirs(od, exist_ok=True)
t0 = S['t0']
def mmss(t): return f"{int(t // 60)}:{t % 60:04.1f}"
L = S['layers']
# layers at once (song+stem) per second, using segments
ps = S['per_second']
lay_at = []; song_at = []
for p in ps:
    t = p['t'] + 0.5
    act = [l for l in L if any(s['mix_start'] <= t < s['mix_end'] for s in l['segments'])]
    lay_at.append(len(act)); song_at.append(len({l['song']['slug'] for l in act}))
import re as _re
def fam(t):
    w = _re.sub(r'[^a-z ]', '', _re.sub(r'[\(\[].*', '', t.lower()).replace('fuckumean', 'fukumean')).split()
    w = [x for x in w if x not in ('edit', 'freestyle', 'remix', 'without', 'red')]
    return ' '.join(w[:3])
FAM = {l['song']['slug']: fam(l['song']['title']) for l in L}
for l in L: l['song']['family'] = FAM[l['song']['slug']]
fam_at = []
for p in ps:
    t = p['t'] + 0.5
    fam_at.append(len({FAM[l['song']['slug']] for l in L if any(s['mix_start'] <= t < s['mix_end'] for s in l['segments'])}))
fam_at = np.array(fam_at)
lay_at = np.array(lay_at); song_at = np.array(song_at)
exp = np.array([p['explained'] for p in ps])
songs = collections.OrderedDict()
for l in sorted(L, key=lambda l: l['segments'][0]['mix_start']):
    k = l['song']['slug']; d = songs.setdefault(k, {'artist': l['song']['artist'], 'title': l['song']['title'], 'stems': {}, 'rate': l['rate']})
    d['stems'][l['stem']] = [(s['mix_start'], s['mix_end'], s['song_start']) for s in l['segments']]
shz = [json.loads(x) for x in open(sys.argv[3])] if len(sys.argv) > 3 else []
shz_titles = collections.Counter(f"{r['artist']} – {r['title']}" for r in shz if r.get('title'))
cov = S['coverage']
out = []
out.append(f"# Decode pilot: DJ Norita TrR1cND, window {mmss(t0)}–{mmss(t0 + S['duration'])}\n")
out.append("Status: PILOT / PARTIAL. Explain-and-subtract on htdemucs stems; matches are only accepted on strong alignment (z-score of spectro-onset xcorr), nothing hand-filled.\n")
out.append("## Coverage\n")
out.append(f"- Stem energy explained (sum over 4 stems, magnitude-domain fit, clipped to the mix): **{cov['energy_explained_total'] * 100:.1f}%**")
out.append(f"- Per stem: " + ", ".join(f"{k} {v * 100:.1f}%" for k, v in cov['per_stem'].items()))
out.append(f"- Seconds with ≥50% explained: {cov['seconds_ge50pct'] * 100:.1f}%")
out.append(f"- Distinct songs at once (versions/edits of one song grouped): max **{fam_at.max()}**, mean {fam_at.mean():.2f}; recordings at once (an edit and its original both fitted count twice): max {song_at.max()}, mean {song_at.mean():.2f}; song+stem layers at once: max {lay_at.max()}, mean {lay_at.mean():.2f}")
out.append(f"- Shazam polls: {len(shz)} clips (mix every 7.5 s; vocals/other every 10 s; bass/drums every 20 s), {sum(1 for r in shz if r.get('title'))} IDs, {sum(1 for r in shz if r.get('err'))} throttled/timeouts\n")
out.append("## Songs found (aligned layers)\n")
out.append("| song | rate | stems: mix time ranges |\n|---|---|---|")
for k, d in songs.items():
    st = "; ".join(f"{s}: " + ", ".join(f"{mmss(a)}–{mmss(b)}" for a, b, _ in v) for s, v in d['stems'].items())
    out.append(f"| {d['artist']} – {d['title']} | {d['rate']:.3f} | {st} |")
out.append("\n## Shazam IDs in the window (candidates, incl. not yet aligned)\n")
for t, n in shz_titles.most_common(): out.append(f"- {t} ({n} hits)")
out.append("\n## Timeline (10 s bins)\n")
out.append("| t | explained | songs at once | songs |\n|---|---|---|---|")
for i in range(0, len(ps), 10):
    sub = ps[i:i + 10]; e = np.mean([p['explained'] for p in sub])
    ss = sorted({s for p in sub for s in p['songs']})
    tag = '' if e >= 0.3 else ' **UNKNOWN**'
    out.append(f"| {mmss(sub[0]['t'])} | {e * 100:.0f}%{tag} | {song_at[i:i + 10].max()} | {', '.join(songs[s]['title'][:40] if s in songs else s for s in ss)} |")
unk = []; cur = None
for p, e in zip(ps, exp):
    if e < 0.3:
        cur = [p['t'], p['t'] + 1] if cur is None else [cur[0], p['t'] + 1]
    elif cur: unk.append(cur); cur = None
if cur: unk.append(cur)
unk = [u for u in unk if u[1] - u[0] >= 3]
out.append("\n## Unknown regions (<30% explained, ≥3 s)\n")
out.append(", ".join(f"{mmss(a)}–{mmss(b)}" for a, b in unk) or "none")
out.append("\n## Residual events (per stem, >50% of a loud 0.46 s cell unexplained; likely fx/samples/scratches or unknown songs)\n")
for e in S.get('residual_events', []):
    if e['end'] - e['start'] >= 0.9: out.append(f"- {mmss(e['start'])}–{mmss(e['end'])} {e['stem']} resid {e['resid_frac']}")
out.append("\n## Caveats\n- Coverage is magnitude-spectrogram energy explained per stem after per-0.46 s-cell per-band (3 bands) NNLS gain fit; phase/fx not modelled. Pitch shift, fx curves: not decoded yet (null in score).\n- Rate from a 0.80–1.25 grid (step 0.01) shared by all stems of a song; time maps are piecewise-constant offsets per 0.46 s cell (refined ±4 frames inside 4 s tracked blocks) (loops/jumps show as new segments).\n- Several versions of one song (original + DJ edits found by stem Shazam) can be fitted at once; they share the energy via NNLS. Grouped as `song.family`.\n- Lyrics: LRCLIB timing refers to the album version; for remixes/edits the mapped line times can be off.\n- Region 47:13–49:15 stays unexplained: Shazam returns nothing or only DJ edits (Night Club, Tokyo Drift) whose fetched audio does not align — the fetched files are probably other versions.\n- Originals fetched by YouTube search (first hit); a wrong version lowers coverage, it never adds fake layers.")
open(f'{od}/report.md', 'w').write("\n".join(out) + "\n")
S['schema'] = 'djsugar.setscore.v0'
S['summary'] = {'max_distinct_songs_at_once': int(fam_at.max()), 'mean_distinct_songs_at_once': round(float(fam_at.mean()), 2), 'max_recordings_at_once': int(song_at.max()), 'mean_recordings_at_once': round(float(song_at.mean()), 2),
                'max_layers_at_once': int(lay_at.max()), 'mean_layers_at_once': round(float(lay_at.mean()), 2), 'unknown_regions': unk}
json.dump(S, open(f'{od}/score.json', 'w'), indent=1)
try:
    import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
    fig, ax = plt.subplots(figsize=(14, 0.35 * len(L) + 2))
    cols = {'vocals': 'C3', 'drums': 'C0', 'bass': 'C2', 'other': 'C1'}
    for i, l in enumerate(sorted(L, key=lambda l: (l['song']['slug'], l['stem']))):
        for s in l['segments']: ax.barh(i, s['mix_end'] - s['mix_start'], left=s['mix_start'], color=cols[l['stem']])
        ax.text(t0, i, f"{l['song']['title'][:28]} [{l['stem']}]", fontsize=7, va='center')
    ax.set_xlabel('mix time (s)'); ax.set_yticks([]); fig.tight_layout(); fig.savefig(f'{od}/layers.png', dpi=80)
except Exception as e: print('png', e)
print(open(f'{od}/report.md').read()[:1500])
