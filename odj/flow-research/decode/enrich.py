# enrich.py score.json origdir windir : add song facts, played tempo/key, sections, vocal presence, lyrics, mix paths
import sys, json, os, re, urllib.request, urllib.parse, numpy as np, librosa
S = json.load(open(sys.argv[1])); od, wd = sys.argv[2], sys.argv[3]
NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B']
MAJ = np.array([6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88])
MIN = np.array([6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17])
def key_of(y, sr):
    c = librosa.feature.chroma_cqt(y=y, sr=sr).mean(1); best = (-9, None)
    for i in range(12):
        for prof, q in ((MAJ, ''), (MIN, 'm')):
            r = np.corrcoef(np.roll(prof, i), c)[0, 1]
            if r > best[0]: best = (r, NAMES[i] + q)
    return best[1], round(float(best[0]), 2)
def shift_key(k, st):
    if k is None: return None
    m = k.endswith('m'); i = NAMES.index(k.rstrip('m')); return NAMES[(i + int(round(st))) % 12] + ('m' if m else '')
_bt = None
def beats(path):
    global _bt
    try:
        from beat_this.inference import File2Beats
        if _bt is None: _bt = File2Beats(checkpoint_path='final0', device='cpu', dbn=False)
        b, d = _bt(path); return [round(float(x), 3) for x in b], [round(float(x), 3) for x in d], 'beat_this'
    except Exception as e:
        y, sr = librosa.load(path, sr=22050, mono=True); _, bf = librosa.beat.beat_track(y=y, sr=sr)
        b = librosa.frames_to_time(bf, sr=sr); return [round(float(x), 3) for x in b], [round(float(x), 3) for x in b[::4]], 'librosa'
def sections(y, sr, nb):
    """coarse sections from RMS novelty; labels by energy rank (intro/outro by position)."""
    hop = 2048; rms = librosa.feature.rms(y=y, hop_length=hop)[0]; t = librosa.frames_to_time(np.arange(len(rms)), sr=sr, hop_length=hop)
    ch = librosa.feature.chroma_cqt(y=y, sr=sr, hop_length=hop); X = np.vstack([ch, librosa.util.normalize(rms)[None] * 3])
    k = max(4, min(10, int(t[-1] // 20)))
    b = librosa.segment.agglomerative(X, k); bt = list(t[b]) + [t[-1]]
    segs = []; E = [rms[b[i]:(b[i + 1] if i + 1 < len(b) else len(rms))].mean() for i in range(len(b))]
    med = np.median(E)
    for i in range(len(b)):
        lab = 'intro' if i == 0 else 'outro' if i == len(b) - 1 else ('drop/chorus' if E[i] > med * 1.15 else 'verse/break' if E[i] < med * 0.85 else 'verse')
        segs.append({'start': round(float(bt[i]), 1), 'end': round(float(bt[i + 1]), 1), 'label': lab, 'rms_db': round(float(20 * np.log10(E[i] + 1e-9)), 1)})
    return segs
def lrclib(artist, title):
    t = re.sub(r'\s*[\(\[].*?[\)\]]', '', title).strip(); a = artist.split('&')[0].split(',')[0].strip()
    for q in ({'artist_name': a, 'track_name': t}, {'q': f'{a} {t}'}):
        try:
            u = 'https://lrclib.net/api/search?' + urllib.parse.urlencode(q)
            r = json.load(urllib.request.urlopen(urllib.request.Request(u, headers={'User-Agent': 'djsugar-decoder/0.1'}), timeout=20))
            r = [x for x in r if x.get('syncedLyrics')] or r
            if r: return r[0]
        except Exception: pass
    return None
def parse_lrc(s):
    out = []
    for l in s.splitlines():
        m = re.match(r'\[(\d+):(\d+(?:\.\d+)?)\](.*)', l)
        if m and m[3].strip(): out.append((int(m[1]) * 60 + float(m[2]), m[3].strip()))
    return out
facts = {}
for L in S['layers']:
    sl = L['song']['slug']
    if sl not in facts:
        p = f'{od}/{sl}.wav'; y, sr = librosa.load(p, sr=22050, mono=True)
        b, d, src = beats(p); bpm = float(60 / np.median(np.diff(b))) if len(b) > 2 else None
        k, kc = key_of(y, sr)
        v, _ = librosa.load(f'{od}/htdemucs/{sl}/vocals.wav', sr=22050, mono=True)
        vr = librosa.feature.rms(y=v, hop_length=22050)[0]; vr_db = 20 * np.log10(vr + 1e-9)
        r = librosa.feature.rms(y=y, hop_length=22050)[0]
        ly = lrclib(L['song']['artist'], L['song']['title'])
        facts[sl] = {'duration': round(len(y) / sr, 1), 'bpm': round(bpm, 2) if bpm else None, 'key': k, 'key_conf': kc,
                     'beats': b, 'downbeats': d, 'beat_source': src, 'sections': sections(y, sr, len(b)),
                     'loudness_db_1s': [round(float(x), 1) for x in 20 * np.log10(r + 1e-9)],
                     'vocal_present_1s': [int(x > vr_db.max() - 25) for x in vr_db],
                     'lyrics_source': ('lrclib synced' if ly and ly.get('syncedLyrics') else 'lrclib plain (untimed)' if ly else None),
                     '_lrc': parse_lrc(ly['syncedLyrics']) if ly and ly.get('syncedLyrics') else None,
                     'lrclib_id': ly.get('id') if ly else None}
        print(sl, facts[sl]['bpm'], k, facts[sl]['lyrics_source'], flush=True)
    F = facts[sl]; r = L['rate']
    L['played'] = {'bpm': round(F['bpm'] * r, 2) if F['bpm'] else None, 'rate': r,
                   'key_if_no_keylock': shift_key(F['key'], 12 * np.log2(r)), 'key_if_keylock': F['key'],
                   'pitch_shift_st_if_no_keylock': round(float(12 * np.log2(r)), 2)}
    def sec_at(st): return next((x['label'] for x in F['sections'] if x['start'] <= st < x['end']), None)
    for s in L['segments']:
        s['section_at_entry'] = sec_at(s['song_start']); s['section_at_exit'] = sec_at(s['song_end'])
    if L['stem'] == 'vocals' and F['_lrc']:
        lines = []
        for s in L['segments']:
            for i, (t, txt) in enumerate(F['_lrc']):
                if s['song_start'] <= t < s['song_end']:
                    lines.append({'mix_t': round(s['mix_start'] + (t - s['song_start']) / r, 2), 'song_t': round(t, 2), 'line': txt})
        L['lyrics'] = sorted({(x['mix_t'], x['line']): x for x in lines}.values(), key=lambda x: x['mix_t'])
    else: L['lyrics'] = None
for f in facts.values(): f.pop('_lrc')
S['song_facts'] = facts
# mix paths (window), 15 s
y, sr = librosa.load(f'{wd}/mix.wav', sr=22050, mono=True); t0 = S['t0']; path = []
for a in range(0, int(len(y) / sr) - 14, 15):
    seg = y[a * sr:(a + 15) * sr]; tempo = float(np.atleast_1d(librosa.beat.beat_track(y=seg, sr=sr)[0])[0]); k, kc = key_of(seg, sr)
    path.append({'t': t0 + a, 'bpm': round(tempo, 1), 'key': k, 'key_conf': kc, 'rms_db': round(float(20 * np.log10(np.sqrt((seg ** 2).mean()) + 1e-9)), 1)})
S['mix_path_15s'] = path
la = []
for p in S['per_second']:
    t = p['t'] + 0.5; la.append(sum(1 for L in S['layers'] if any(s['mix_start'] <= t < s['mix_end'] for s in L['segments'])))
S['layers_at_once_1s'] = la
json.dump(S, open(sys.argv[1], 'w'), indent=1)

def mmss(t): return f"{int(t // 60)}:{t % 60:04.1f}"
rp = os.path.join(os.path.dirname(sys.argv[1]), 'report.md'); R = open(rp).read().split('\n## Song facts')[0]
o = ['\n## Song facts (originals) and what she changed\n', '| song | orig bpm | orig key | rate | played bpm | key (no keylock / keylock) | lyrics |', '|---|---|---|---|---|---|---|']
seen = set()
for L in S['layers']:
    sl = L['song']['slug']
    if sl in seen: continue
    seen.add(sl); F = facts[sl]; P = L['played']
    o.append(f"| {L['song']['artist']} – {L['song']['title'][:40]} | {F['bpm']} | {F['key']} ({F['key_conf']}) | {P['rate']} | {P['bpm']} | {P['key_if_no_keylock']} / {P['key_if_keylock']} | {F['lyrics_source']} |")
o.append('\n## Lyrics on the mix vocal layers (mix time, from LRCLIB synced through the time map)\n')
ev = sorted((x['mix_t'], L['song']['title'][:28], x['line']) for L in S['layers'] if L.get('lyrics') for x in L['lyrics'])
for t, ti, line in ev: o.append(f"- {mmss(t)} [{ti}] {line}")
if not ev: o.append('none timed yet')
o.append('\n## Mix tempo/key/energy path (15 s)\n')
o.append(' | '.join(f"{mmss(p['t'])} {p['bpm']:.0f} {p['key']} {p['rms_db']}dB" for p in S['mix_path_15s']))
open(rp, 'w').write(R + '\n'.join(o) + '\n')
