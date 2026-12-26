# worker.py: bulk set decoder (VM). Claims sets from GCS, separates, decodes per 600 s window, merges, enriches,
# extracts transition / in-song moves, uploads gs://B/scores/<set>/{score.json,moves.json,report.md}.
import os, sys, json, re, subprocess, time, glob, shutil, hashlib, socket
B = 'gs://djsugar-flow-recreate'
W = os.path.expanduser('~/w'); os.makedirs(W, exist_ok=True)
PY = os.path.expanduser('~/v/bin/python'); DEMUCS = os.path.expanduser('~/v/bin/demucs')
HOST = socket.gethostname(); NCPU = os.cpu_count()
WIN = 600; STEMS = ['vocals', 'drums', 'bass', 'other']
BAD = re.compile(r'instrumental|sped ?up|slowed|nightcore|karaoke|acapella|a capella|8d audio|reverb|type beat|cover|1 hour|loop', re.I)

def sh(c, check=True):
    print('+', c[:200], flush=True); r = subprocess.run(c, shell=True)
    if check and r.returncode: raise RuntimeError(f'fail {r.returncode}: {c[:200]}')
    return r.returncode
def gexists(u): return subprocess.run(f'gcloud storage ls {u}', shell=True, capture_output=True).returncode == 0
def gcat(u):
    r = subprocess.run(f'gcloud storage cat {u}', shell=True, capture_output=True, text=True); return r.stdout if r.returncode == 0 else None
def gput_text(u, txt, nomatch=False):
    p = f'{W}/_put.txt'; open(p, 'w').write(txt)
    return subprocess.run(f'gcloud storage cp {"--if-generation-match=0 " if nomatch else ""}{p} {u}', shell=True, capture_output=True).returncode == 0

def claim(sd):
    u = f'{B}/scores/{sd}/claim'
    if gput_text(u, f'{HOST} {time.time()}', nomatch=True): return True
    c = (gcat(u) or '').split()
    if c and c[0] == HOST: return True
    if len(c) == 2 and time.time() - float(c[1]) > 5400:   # stale (preempted VM gone)
        return gput_text(u, f'{HOST} {time.time()}')
    return False

def usable(t):
    if t.get('status') != 'fetched' or not t.get('audio'): return False
    if (t.get('match') or 0) < 0.6: return False
    st = (t.get('source_title') or ''); want = (t.get('title') or '') + ' ' + (t.get('artist') or '')
    m = BAD.findall(st)
    return not [x for x in m if x.lower() not in want.lower()]

def sep(src, outdir, tag):
    """htdemucs -> 22.05 kHz mono flac stems in outdir/<stem>.flac (GCS checkpointed)."""
    if all(os.path.exists(f'{outdir}/{k}.wav') for k in STEMS): return True
    os.makedirs(outdir, exist_ok=True); g = f'{B}/work/{tag}'
    if gexists(f'{g}/other.flac'):
        sh(f'gcloud storage cp "{g}/*.flac" {outdir}/')
    else:
        tmp = f'{W}/_sep'; shutil.rmtree(tmp, ignore_errors=True)
        rc = sh(f'OMP_NUM_THREADS={NCPU} {DEMUCS} -n htdemucs -d cpu -j 1 --shifts 1 --overlap 0.1 --segment 7 -o {tmp} "{src}" > {W}/demucs.log 2>&1', check=False)
        d = glob.glob(f'{tmp}/htdemucs/*')
        if rc or not d: return False
        for k in STEMS: sh(f'ffmpeg -v quiet -y -i {d[0]}/{k}.wav -ac 1 -ar 22050 {outdir}/{k}.flac')
        sh(f'gcloud storage cp {outdir}/*.flac {g}/')
    for k in STEMS: sh(f'ffmpeg -v quiet -y -i {outdir}/{k}.flac {outdir}/{k}.wav')
    return True

def dur(p):
    return float(subprocess.run(f'ffprobe -v quiet -show_entries format=duration -of csv=p=0 "{p}"', shell=True, capture_output=True, text=True).stdout.strip() or 0)

def process(S):
    sh(f'gcloud storage cp "{B}/code/bulkdec/*.py" {W}/')
    sd = S['mix_audio'].split('/')[-2]; D = f'{W}/{sd}'; os.makedirs(D, exist_ok=True)
    sh(f'gcloud storage cp "{S["mix_audio"]}" {D}/mix.m4a')
    sh(f'ffmpeg -v quiet -y -i {D}/mix.m4a -ac 2 -ar 44100 {D}/mix.wav')
    T = dur(f'{D}/mix.wav'); tl = sorted(S['tracklist'], key=lambda t: t['t_start'])
    # slots from tracklist priors
    for i, t in enumerate(tl): t['_slot'] = (t['t_start'], tl[i + 1]['t_start'] if i + 1 < len(tl) else T)
    # originals
    O = f'{D}/orig'; os.makedirs(f'{O}/htdemucs', exist_ok=True); seen = {}; cands = []
    for i, t in enumerate(tl):
        if not usable(t): t['_skip'] = 'weak/missing match'; continue
        ext = t['audio'].rsplit('.', 1)[-1]; sl = f'{i:02d}'; f = f'{O}/{sl}.{ext}'
        if sh(f'gcloud storage cp "{t["audio"]}" {f}', check=False): t['_skip'] = 'audio missing'; continue
        h = hashlib.md5(open(f, 'rb').read()).hexdigest()
        if h in seen: t['_skip'] = f'duplicate audio of {seen[h]}'; continue
        seen[h] = sl
        sh(f'ffmpeg -v quiet -y -i {f} -ac 2 -ar 44100 {O}/{sl}.wav')
        if not sep(f'{O}/{sl}.wav', f'{O}/htdemucs/{sl}', f'{sd}/orig/{sl}'): t['_skip'] = 'demucs failed'; continue
        cands.append({'artist': t['artist'], 'title': t['title'], 'slug': sl, 'ok': True, 'key': None, 'slot': t['_slot'], 'id': t['id']})
    # mix separation per chunk, decode per window
    wins = []
    iv = []
    for t in tl[1:]:
        a, b = max(0, t['t_start'] - 60), min(T, t['t_start'] + 60)
        if iv and a <= iv[-1][1]: iv[-1][1] = max(iv[-1][1], b)
        else: iv.append([a, b])
    for wi, (w0, w1) in enumerate(iv):
        w0 = int(w0)
        if w1 - w0 < 20: continue
        res_u = f'{B}/work/{sd}/win/{wi:02d}.json'; r = gcat(res_u)
        if r: wins.append(json.loads(r)); continue
        cw = f'{D}/c{wi:02d}'; os.makedirs(cw, exist_ok=True)
        sh(f'ffmpeg -v quiet -y -ss {w0} -t {w1 - w0} -i {D}/mix.wav {cw}/mix.wav')
        if not sep(f'{cw}/mix.wav', f'{cw}/st', f'{sd}/mix/{wi:02d}'): raise RuntimeError('mix demucs failed')
        wc = []
        for c in cands:
            a, b = c['slot']
            if b < w0 - 150 or a > w1 + 150: continue
            lo, hi = max(a, w0) - w0, min(b, w1) - w0
            pts = [lo + 10, (lo + hi) / 2, hi - 20] if hi - lo > 40 else [max(0, (lo + hi) / 2)]
            if hi < 0: pts = [5]
            if lo > w1 - w0: pts = [w1 - w0 - 10]
            pts = [min(max(2, p), w1 - w0 - 6) for p in pts]
            wc.append(dict(c, hits=[[None, p, None] for p in pts]))
        out = f'{cw}/dec'
        if wc:
            json.dump(wc, open(f'{cw}/cands.json', 'w'))
            sh(f'NOAUDIO=1 {PY} {W}/decode.py {cw}/st {cw}/cands.json {O} {out} {w0} > {cw}/dec.log 2>&1')
            R = json.load(open(f'{out}/score_iter.json'))
        else:
            R = {'t0': w0, 'duration': w1 - w0, 'coverage': {'energy_explained_total': 0.0}, 'layers': [], 'per_second': [], 'residual_events': [], 'rates': {}}
        R['window'] = [w0, w1]; open(f'{cw}/res.json', 'w').write(json.dumps(R))
        sh(f'gcloud storage cp {cw}/res.json {res_u}'); wins.append(R)
        shutil.rmtree(cw, ignore_errors=True)
    # merge + enrich + moves
    json.dump({'set': S, 'cands': cands, 'wins': wins, 'T': T, 'tl': tl}, open(f'{D}/merge_in.json', 'w'))
    sh(f'{PY} {W}/assemble.py {D}/merge_in.json {O} {D}/out > {D}/assemble.log 2>&1')
    sh(f'gcloud storage cp {D}/out/* {B}/scores/{sd}/')
    shutil.rmtree(D, ignore_errors=True)

def main():
    sh(f'gcloud storage cp -r "{B}/code/bulkdec/*" {W}/')
    sets = [json.loads(l) for l in open(f'{W}/bulk_manifest.jsonl')]
    sets = [s for s in sets if s.get('status') == 'ok']
    sets.sort(key=lambda s: -sum(usable(t) for t in s['tracklist']) / max(1, len(s['tracklist'])))
    if os.environ.get('REV'): sets = sets[::-1]
    for S in sets:
        sd = S['mix_audio'].split('/')[-2]
        if gexists(f'{B}/scores/{sd}/score.json') or gexists(f'{B}/scores/{sd}/FAILED'): continue
        if not claim(sd): continue
        try: process(S)
        except Exception as e:
            print('SETFAIL', sd, e, flush=True)
            n = int((gcat(f'{B}/scores/{sd}/fails') or '0').strip() or 0) + 1; gput_text(f'{B}/scores/{sd}/fails', str(n))
            if n >= 2: gput_text(f'{B}/scores/{sd}/FAILED', str(e)[:2000])
            subprocess.run(f'gcloud storage rm {B}/scores/{sd}/claim', shell=True)
    print('ALLDONE', flush=True)
if __name__ == '__main__': main()
