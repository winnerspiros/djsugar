# wholeset.py SET : whole-set decode (every second of the mix, not only transition windows).
# Needs on the VM (boot.sh): ~/w/mix.wav, ~/w/sep/htdemucs/c<i>/<stem>.wav (560 s chunks), ~/v venv, yt.
# Needs in GCS: work/SET/shz.jsonl (Shazam every 7.5 s from the local host; GCP IPs are throttled).
# Tracklist = Shazam runs (>= 2 hits of one key); originals by ytsearch1 + htdemucs (bulk/worker.sep);
# mix split into contiguous WIN s windows, decode.py per window with the Shazam offsets as anchors,
# bulk/assemble.py merges into score.json (djsugar.setscore.v0) + moves.json. Output: scores/SET/.
import os, sys, json, glob, shutil, collections
sys.path.insert(0, os.path.expanduser('~/w'))
import worker as wk
from worker import sh, gcat, B, PY, W
SET = sys.argv[1]; WIN = int(os.environ.get('WIN', 150)); CH = 560
D = W; O = f'{D}/orig'; os.makedirs(f'{O}/htdemucs', exist_ok=True)
T = wk.dur(f'{D}/mix.wav')
hits = [json.loads(l) for l in gcat(f'{B}/work/{SET}/shz.jsonl').splitlines() if l.strip()]
hits = sorted([h for h in hits if h.get('key')], key=lambda h: h['t'])
by = collections.defaultdict(list)
for h in hits: by[h['key']].append(h)
tl = []
for k, hs in by.items():
    if len(hs) < 2: continue
    tl.append({'id': k, 'artist': hs[0]['artist'], 'title': hs[0]['title'], 't_start': hs[0]['t'],
               '_slot': (max(0, hs[0]['t'] - 45), min(T, hs[-1]['t'] + 55)), 'hits': [(h['t'], h['offset']) for h in hs]})
tl.sort(key=lambda t: t['t_start'])
print('songs', len(tl), flush=True)
cands = []
for i, t in enumerate(tl):
    sl = f'{i:02d}'; f = f'{O}/{sl}.m4a'; g = f'{B}/work/{SET}/orig/{sl}.m4a'
    if not os.path.exists(f) and sh(f'gcloud storage cp {g} {f}', check=False):
        q = f"ytsearch1:{t['artist']} - {t['title']}".replace('"', '')
        if sh(f'yt -q -f bestaudio[ext=m4a]/bestaudio -o {O}/{sl}.dl "{q}"', check=False): t['_skip'] = 'download failed'; continue
        sh(f'ffmpeg -v quiet -y -i {O}/{sl}.dl -c:a aac -b:a 160k {f} && gcloud storage cp {f} {g}')
    sh(f'ffmpeg -v quiet -y -i {f} -ac 2 -ar 44100 {O}/{sl}.wav')
    if not wk.sep(f'{O}/{sl}.wav', f'{O}/htdemucs/{sl}', f'{SET}/orig/{sl}'): t['_skip'] = 'demucs failed'; continue
    cands.append({'artist': t['artist'], 'title': t['title'], 'slug': sl, 'ok': True, 'key': None, 'slot': t['_slot'], 'id': t['id'], '_hits': t['hits']})
# full-length 22.05 kHz mono mix stems
FS = f'{D}/fullstem'; os.makedirs(FS, exist_ok=True)
nch = len(glob.glob(f'{D}/sep/htdemucs/c*'))
for k in wk.STEMS:
    if os.path.exists(f'{FS}/{k}.wav'): continue
    lst = f'{FS}/{k}.txt'; open(lst, 'w').write(''.join(f"file '{D}/sep/htdemucs/c{i}/{k}.wav'\n" for i in range(nch)))
    sh(f'ffmpeg -v quiet -y -f concat -safe 0 -i {lst} -ac 1 -ar 22050 {FS}/{k}.wav')
wins = []
for wi, w0 in enumerate(range(0, int(T), WIN)):
    w1 = min(T, w0 + WIN)
    if w1 - w0 < 20: continue
    res_u = f'{B}/work/{SET}/win/{wi:03d}.json'; r = gcat(res_u)
    if r: wins.append(json.loads(r)); continue
    cw = f'{D}/w{wi:03d}'; os.makedirs(f'{cw}/st', exist_ok=True)
    for k in wk.STEMS: sh(f'ffmpeg -v quiet -y -ss {w0} -t {w1 - w0} -i {FS}/{k}.wav {cw}/st/{k}.wav')
    wc = []
    for c in cands:
        a, b = c['slot']
        if b < w0 - 30 or a > w1 + 30: continue
        hs = [[None, t - w0, off] for t, off in c['_hits'] if w0 - 5 <= t <= w1 - 8 and off is not None]
        if not hs:
            lo, hi = max(a, w0) - w0, min(b, w1) - w0
            hs = [[None, min(max(2, (lo + hi) / 2), w1 - w0 - 6), None]]
        wc.append(dict({k: v for k, v in c.items() if k != '_hits'}, hits=hs))
    if wc:
        json.dump(wc, open(f'{cw}/cands.json', 'w'))
        sh(f'NOAUDIO=1 {PY} {W}/decode.py {cw}/st {cw}/cands.json {O} {cw}/dec {w0} > {cw}/dec.log 2>&1', check=False)
    try: R = json.load(open(f'{cw}/dec/score_iter.json'))
    except Exception:
        R = {'t0': w0, 'duration': w1 - w0, 'coverage': {'energy_explained_total': 0.0}, 'layers': [], 'per_second': [], 'residual_events': [], 'rates': {}}
    R['window'] = [w0, w1]; open(f'{cw}/res.json', 'w').write(json.dumps(R))
    sh(f'gcloud storage cp {cw}/res.json {res_u}'); wins.append(R)
    print('WIN', wi, w0, R['coverage'].get('energy_explained_total'), flush=True)
    shutil.rmtree(cw, ignore_errors=True)
S = {'key': SET, 'set_url': f'https://youtu.be/{SET}', 'name': f'{SET} whole-set decode', 'scene': None, 'mix_audio': f'{B}/work/{SET}/nmix.webm'}
for c in cands: c.pop('_hits', None)
json.dump({'set': S, 'cands': cands, 'wins': wins, 'T': T, 'tl': tl}, open(f'{D}/merge_in.json', 'w'))
sh(f'{PY} {W}/assemble.py {D}/merge_in.json {O} {D}/out > {D}/assemble.log 2>&1', check=False)
sh(f'gcloud storage cp {D}/out/* {D}/assemble.log {B}/scores/{SET}/', check=False)
print('FULLDONE', flush=True)
