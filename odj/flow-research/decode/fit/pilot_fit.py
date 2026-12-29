# pilot_fit.py (GCP VM): deckfit on the 200-mix pilot (gs://B/events/jobs/jobs_pilot.jsonl). Per mix: the mix
# audio (yt-dlp) and each change's two songs (ytfetch, the app's YouTube client; yt-dlp fallback), the same
# windows as ev_worker.py (+-60 s, at most MAXT changes), songs placed by the aligner's in/out points (a linear map),
# then a coarse +-0.6 s offset search on the deck's solo stretch and deckfit's fine refine.
# Writes gs://B/events/fit/<mix_id>.json: per window, per deck per beat {fader_db, low, mid, high, filter, conf, obs}.
# usage: JOBS=~/jobs_v4.jsonl python -I pilot_fit.py  (default ~/jobs_pilot.jsonl; claims gs://B/events/fitclaim/<mix_id>; env NPROC workers in parallel)
import os, sys, json, glob, subprocess, time, socket, shutil
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F
import align as AL
import dtwplace as DP
PLACE = os.environ.get('PLACE', 'dtw')

B = os.environ.get('FITB', 'gs://djsugar-flow-recreate/events')
HOST = socket.gethostname(); HALF = 60.0; MAXT = int(os.environ.get('MAXT', 10))
W = os.path.expanduser(f'~/pw{os.getpid()}'); os.makedirs(W, exist_ok=True)
eq, fl = F.templates()


class Busy(Exception):
    pass


def run(c, check=False, timeout=900):
    return subprocess.run(c, shell=True, capture_output=True, text=True, timeout=timeout)


def gexists(u): return run(f'gcloud storage ls {u}').returncode == 0


def gput(u, txt, nomatch=False):
    p = f'{W}/_put'; open(p, 'w').write(txt)
    return run(f'gcloud storage cp {"--if-generation-match=0 " if nomatch else ""}{p} {u}').returncode == 0


YTGAP = float(os.environ.get('YTGAP', 6))  # seconds between YouTube fetches over all workers on the host


def yt_turn():
    """Wait for this host's next YouTube slot (a file lock and a shared stamp), so parallel workers do not get
    the VM's address flagged as a bot."""
    import fcntl
    with open('/tmp/yt.lock', 'a+') as f:
        fcntl.flock(f, fcntl.LOCK_EX); f.seek(0)
        last = float(f.read() or 0); wait = last + YTGAP - time.time()
        if wait > 0: time.sleep(wait)
        f.seek(0); f.truncate(); f.write(str(time.time())); f.flush()


CANARY = os.environ.get('YTCANARY', 'dQw4w9WgXcQ')
_canary = [0.0, True]  # last check time, host ok


def host_ok():
    """A bot wall on one song can be that video's own login gate (age or region): the host is only flagged if a
    known public video fails too. Cached for a minute."""
    if time.time() - _canary[0] > 60:
        d = f'{W}/canary'; shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        yt_turn(); r = run(f'ytfetch --id {CANARY} {d}', timeout=300)
        _canary[:] = [time.time(), r.returncode == 0 and 'bot' not in r.stderr]; shutil.rmtree(d, ignore_errors=True)
    return _canary[1]


def fetch_song(vid):
    out = f'{W}/t_{vid}'
    for f in glob.glob(out + '.*'): return f
    os.makedirs(f'{W}/yt', exist_ok=True)
    bot = False
    try:
        for _ in range(3):
            yt_turn(); r = run(f'ytfetch --id {vid} {W}/yt', timeout=600)
            bot = 'bot' in r.stderr
            if not bot: break
            if host_ok(): return None  # this video is login-gated; the host is fine
            time.sleep(90)
        p = r.stdout.strip().splitlines()[-1] if r.returncode == 0 and r.stdout.strip() else ''
        if p and os.path.exists(p):
            dst = out + os.path.splitext(p)[1]; os.replace(p, dst); return dst
    except Exception:
        pass
    yt_turn(); r = run(f'yt-dlp -q --no-playlist -f bestaudio/best --max-filesize 60M -o "{out}.%(ext)s" https://www.youtube.com/watch?v={vid}')
    f = glob.glob(out + '.*')
    if f: return f[0]
    # the host is flagged, not the song gone: give the mix back rather than write it with no songs
    if bot or 'not a bot' in r.stderr or '429' in r.stderr: raise Busy('youtube bot check')
    return None


def coarse(M, S, st, sel, span=26):
    """Offset (frames) of the placed song vs the mix over frames sel, log-band-energy correlation."""
    X, ok = F.place(S, st)
    def bands(P): return np.log(np.stack([P[b].sum(0) for b in F.BSEL]) + 1e-9)
    bm = bands(M); bx = bands(X)
    best, bs = -2, 0
    for s in range(-span, span + 1):
        m = sel & np.roll(ok, s)
        if m.sum() < 80: continue
        a = np.roll(bx, s, 1)[:, m]; b = bm[:, m]
        a = (a - a.mean(1, keepdims=True)).ravel(); b = (b - b.mean(1, keepdims=True)).ravel()
        c = float(a @ b / (np.linalg.norm(a) * np.linalg.norm(b) + 1e-9))
        if c > best: best, bs = c, s
    return bs, best


def window(job, i, y, songs):
    A, Bt = job['tracks'][i], job['tracks'][i + 1]
    c = (Bt['in_mix'] + A['out_mix']) / 2
    w0 = max(0.0, c - HALF); w1 = min(len(y) / F.SR - 1, c + HALF)
    bt = np.array(job['beats']); bt = bt[(bt >= w0) & (bt <= w1)]
    if len(bt) < 40: return {'error': 'few beats'}
    seg = y[int(bt[0] * F.SR): int(bt[-1] * F.SR) + F.HOP * 4]
    M = F.stft_pow(seg); T = M.shape[1]
    bb = np.round((bt - bt[0]) * F.FPS).astype(int); keep = bb < T - 1; bb = bb[keep]; bt = bt[keep]
    tm = bt[0] + np.arange(T) / F.FPS
    decks, info = {}, {}
    for nm, t in (('A', A), ('B', Bt)):
        S = songs[t['id']]
        r = (t['out_trk'] - t['in_trk']) / max(t['out_mix'] - t['in_mix'], 1e-3)
        if not 0.85 < r < 1.15: r = 1.0
        st = t['in_trk'] + (tm - t['in_mix']) * r
        # solo stretch: A before B comes in, B after A is gone (the aligner's points), inside the window
        sel = (tm < Bt['in_mix']) if nm == 'A' else (tm > A['out_mix'])
        sel &= (tm >= t['in_mix']) & (tm <= t['out_mix'])
        if sel.sum() < 120: sel = (tm >= t['in_mix']) & (tm <= t['out_mix'])
        s, pitch, cc = AL.coarse(M, S, st, sel, r)
        st_old = st - s / F.FPS * r
        X, okx = F.place(S, st_old, pitch); sh, rc = F.refine_offset(M, X, okx)
        info[nm] = {'rate': round(r, 4), 'pitch': round(pitch, 4), 'coarse_frames': int(s), 'coarse_corr': round(cc, 3),
                    'refine_corr': round(float(rc), 3)}
        if PLACE == 'dtw':
            st_n, pn, pi = DP.place(M, S, r, st, sel)
            Xn, okn = F.place(S, st_n, pn)
            info[nm].update({'dtw_rate': round(pi['rate'], 4), 'dtw_pitch': pn, 'dtw_jumps': pi['jumps'],
                             'dtw_corr': round(DP.flux_corr(M, Xn, okn & sel), 3),
                             'old_corr': round(DP.flux_corr(M, np.roll(X, sh, 1), np.roll(okx, sh) & sel), 3),
                             'dtw_score': round(float(np.median(pi['score'])), 3)})
            decks[nm] = (S, st_n, pn)
        else:
            decks[nm] = (S, st_old, pitch)
    nbeat = len(bb) - 1
    jin = int(np.searchsorted(bt, Bt['in_mix'])); jout = int(np.searchsorted(bt, A['out_mix']))
    jin = min(max(jin, 1), nbeat - 2); jout = min(max(jout, jin), nbeat - 1)
    ja0 = int(np.searchsorted(bt, A['in_mix'])); jb1 = int(np.searchsorted(bt, Bt['out_mix']))
    solo = {'A': (ja0, max(ja0 + 2, jin - 1)), 'B': (min(jout + 8, nbeat - 3), max(min(jb1, nbeat), min(jout + 8, nbeat - 3) + 2))}
    if solo['A'][1] - solo['A'][0] < 4 or solo['B'][1] - solo['B'][0] < 4:
        return {'error': 'no solo stretch', 'info': info}
    dec = F.decode_transition(M, decks, bb, eq, fl, solo, refine=PLACE != 'dtw')
    Xs, G = dec.pop('_Xs'), dec.pop('_G')
    ech = F.echo_test(M, Xs, G, bb, 0, 1, jout, (60 / max(A['bpm_mix'] or 120, 60)) * F.FPS, other_solo=solo['B'])
    ech['beat'] = jout
    gone = F.gone_beat(dec['decks']['A'], jout)
    ech.update(F.echo_test2(M, Xs, G, bb, 0, 1, gone, (60 / max(A['bpm_mix'] or 120, 60)) * F.FPS)); ech['gone'] = gone
    for d in dec['decks'].values():
        for x in d:
            if x: x.pop('w', None)
    return {'beat_t': [round(float(x), 3) for x in bt], 'span': [max(0, jin - 8), min(nbeat, jout + 8)],
            'overlap': [jin, jout], 'solo': solo, 'echo': ech, 'align': info, **dec}


def process(job):
    mid = job['mix_id']
    for f in glob.glob(f'{W}/*'):
        if os.path.isfile(f): os.remove(f)
    for k in range(4):  # SoundCloud's client id read fails in bursts: wait it out, never mark the mix dead for it
        r = run(f'yt-dlp -q -f bestaudio --no-playlist -o {W}/mix.audio "{job["audio_url"]}"')
        a = glob.glob(f'{W}/mix.audio*')
        if a or 'client id' not in r.stderr: break
        time.sleep(30 * (k + 1))
    if not a and 'client id' in r.stderr: raise Busy(r.stderr[-200:])
    if not a: gput(f'{B}/fit/{mid}.FAILED', 'mix download: ' + r.stderr[-400:]); return
    y = F.load(a[0])
    n = len(job['tracks']) - 1
    pick = list(range(n)) if n <= MAXT else sorted({round(k * (n - 1) / (MAXT - 1)) for k in range(MAXT)})
    out = {'mix_id': mid, 'host': HOST, 'windows': {}}
    songs = {}
    for i in pick:
        for k in [k for k in songs if k not in (job['tracks'][i]['id'], job['tracks'][i + 1]['id'])]:
            del songs[k]  # ~50 MB of power frames a song
        try:
            for t in (job['tracks'][i], job['tracks'][i + 1]):
                if t['id'] not in songs:
                    p = fetch_song(t['id']); songs[t['id']] = F.stft_pow(F.load(p)) if p else None
            if any(songs[t['id']] is None for t in (job['tracks'][i], job['tracks'][i + 1])):
                out['windows'][str(i)] = {'error': 'song download'}; continue
            out['windows'][str(i)] = window(job, i, y, songs)
        except Busy:
            raise
        except Exception as e:
            out['windows'][str(i)] = {'error': repr(e)[:300]}
    p = f'{W}/fit.json'; open(p, 'w').write(json.dumps(out, separators=(',', ':')))
    if os.environ.get('ONLY'): shutil.copy(p, os.path.expanduser(f'~/probe_{mid}.json'))
    else: run(f'gcloud storage cp {p} {B}/fit/{mid}.json')
    ok = sum(1 for w in out['windows'].values() if 'error' not in w)
    print('DONE', mid, ok, len(out['windows']), flush=True)


def main():
    jobs = [json.loads(l) for l in open(os.path.expanduser(os.environ.get('JOBS', '~/jobs_pilot.jsonl')))]
    if int(os.environ.get('REV', 0)): jobs = jobs[::-1]
    if os.environ.get('ONLY'):
        for job in jobs:
            if job['mix_id'] in os.environ['ONLY'].split(','): process(job)
        return
    for job in jobs:
        mid = job['mix_id']
        if gexists(f'{B}/fit/{mid}.json') or gexists(f'{B}/fit/{mid}.FAILED'): continue
        if not gput(f'{B}/fitclaim/{mid}', f'{HOST} {time.time()}', nomatch=True): continue
        try: process(job)
        except Busy as e: print('BUSY', mid, e, flush=True); run(f'gcloud storage rm {B}/fitclaim/{mid}'); time.sleep(600)
        except Exception as e: print('FAIL', mid, e, flush=True); gput(f'{B}/fit/{mid}.FAILED', repr(e)[:1000])
    print('ALLDONE', flush=True)


if __name__ == '__main__': main()
