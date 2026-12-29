# v5_fit.py (GCP VM): the v5 pre-stage, then pilot_fit.py's per-change decode. v5 jobs (jobs_v5.jsonl) carry only
# tracklist timestamps (YouTube chapters / descriptions, or Shazam hits every 45 s for the Greek mixes): no beats,
# no song ids, no aligner in/out points. Per mix:
#   1. the mix audio (yt-dlp; cookies come from the image's yt-dlp config, never from the repo),
#   2. beat tracking over the whole mix (librosa onset envelope + beat_track),
#   3. per picked change, both songs: a YouTube search on the tracklist title (60-720 s hits), the audio,
#   4. per song, chroma subsequence DTW of the core of its tracklist span (the middle 70 %, at most 90 s) against
#      the whole song -> rate and song offset (a linear map; dtwplace.py then re-places it per window),
#   5. per change, the crossover: per-frame chroma similarity of the mix to A and to B under those maps, the
#      changepoint between them, and B's entry / A's exit where each song's similarity crosses halfway between its
#      present and absent levels (clamped to 2-40 s from the changepoint),
#   6. pilot_fit.window() on the aligned job (the same windows, deckfit and DTW placement as v4).
# Writes gs://B/fit/v5/fit/<mix_id>.json (pilot_fit's format plus a 'v5' block); claims gs://B/fit/v5/fitclaim/.
# usage: JOBS=~/jobs_v5.jsonl python -I v5_fit.py   (REV=1 walks the jobs backwards; ONLY=id,id probes locally)
import os, sys, json, glob, time, shutil, re
import numpy as np
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE); sys.path.insert(0, os.path.dirname(HERE))
os.environ.setdefault('FITB', 'gs://djsugar-flow-recreate/fit/v5')
import pilot_fit as PF
import deckfit as F
import librosa

B = PF.B; W = PF.W; MAXT = PF.MAXT
CH_HOP = 2048; CFPS = F.SR / CH_HOP


def chroma(y):
    return librosa.feature.chroma_stft(y=y, sr=F.SR, n_fft=4096, hop_length=CH_HOP).astype(np.float32) + 1e-4  # silent frames: no NaN cosine


def onset_env(y, chunk=300):
    """librosa's onset envelope in 5 min chunks: one whole-mix STFT of a 2 h mix is ~2.5 GB, over a 4 GB VM."""
    n = chunk * F.SR; pad = 4 * F.HOP; out = []
    for a in range(0, len(y), n):
        seg = y[max(0, a - pad): a + n]
        e = librosa.onset.onset_strength(y=seg, sr=F.SR, hop_length=F.HOP)
        out.append(e[(pad // F.HOP) if a else 0:][: -(-min(n, len(y) - a) // F.HOP)])
    return np.concatenate(out)


def track_beats(env, chunk=300, ov=15):
    """beat_track per 5 min of envelope (15 s overlap each side), each chunk's own beats kept: one beat_track over
    a 3 h envelope builds a ~1.5 GB tempogram, and a mix's tempo drifts anyway."""
    fps = F.SR / F.HOP; n = int(chunk * fps); o = int(ov * fps); out = []
    for a in range(0, len(env), n):
        lo = max(0, a - o); seg = env[lo: a + n + o]
        if len(seg) < 4 * fps: continue
        _, b = librosa.beat.beat_track(onset_envelope=seg, sr=F.SR, hop_length=F.HOP, units='time')
        b = b + lo / fps; out.append(b[(b >= a / fps) & (b < (a + n) / fps)])
    b = np.concatenate(out) if out else np.zeros(0)
    if len(b) > 2:  # a beat on both sides of a seam: drop the second of any pair closer than 40 % of the median gap
        g = np.median(np.diff(b)); keep = np.concatenate([[True], np.diff(b) > 0.4 * g]); b = b[keep]
    return b


def search(title):
    """First YouTube hit for the tracklist title that is song length."""
    q = re.sub(r'^[\s\-–]+', '', title or '').strip()
    if len(q) < 3: return None
    PF.yt_turn()
    r = PF.run(f'yt-dlp --flat-playlist -J {json.dumps("ytsearch5:" + q)}', timeout=120)
    try: ents = json.loads(r.stdout).get('entries') or []
    except Exception: return None
    for e in ents:
        d = e.get('duration') or 0
        if 60 <= d <= 720 and e.get('id'): return e['id']
    return None


def fetch(vid):
    """Song audio by id: yt-dlp first (it has the cookies), the app's ytfetch client as the fallback."""
    out = f'{W}/t_{vid}'
    for f in glob.glob(out + '.*'): return f
    PF.yt_turn(); r = PF.run(f'yt-dlp -q --no-playlist -f bestaudio/best --max-filesize 60M -o "{out}.%(ext)s" '
                             f'https://www.youtube.com/watch?v={vid}', timeout=600)
    f = glob.glob(out + '.*')
    if f: return f[0]
    bot = 'not a bot' in r.stderr or '429' in r.stderr or 'Sign in to confirm' in r.stderr
    os.makedirs(f'{W}/yt', exist_ok=True)
    PF.yt_turn(); r2 = PF.run(f'ytfetch --id {vid} {W}/yt', timeout=600)
    p = r2.stdout.strip().splitlines()[-1] if r2.returncode == 0 and r2.stdout.strip() else ''
    if p and os.path.exists(p):
        dst = out + os.path.splitext(p)[1]; os.replace(p, dst); return dst
    if bot and not canary(): raise PF.Busy('youtube bot check')
    return None


_can = [0.0, True]


def canary():
    if time.time() - _can[0] > 60:
        d = f'{W}/canary'; shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        PF.yt_turn(); r = PF.run(f'yt-dlp -q -f bestaudio --max-filesize 20M -o "{d}/c.%(ext)s" '
                                 f'https://www.youtube.com/watch?v={PF.CANARY}', timeout=300)
        _can[:] = [time.time(), bool(glob.glob(d + '/c.*'))]; shutil.rmtree(d, ignore_errors=True)
    return _can[1]


def dtw_map(Cm, t0, Cs, a, b):
    """Song time at mix time: (rate, song time at a, mean DTW cost) from the core of the span [a, b]."""
    L = b - a; c0 = a + 0.15 * L; c1 = b - 0.15 * L
    if c1 - c0 > 90: m = (c0 + c1) / 2; c0, c1 = m - 45, m + 45
    i0 = max(0, int((c0 - t0) * CFPS)); i1 = min(Cm.shape[1], int((c1 - t0) * CFPS))
    if i1 - i0 < 40 or Cs.shape[1] < 40: return None
    D, wp = librosa.sequence.dtw(X=Cm[:, i0:i1], Y=Cs, subseq=True, metric='cosine')
    wp = wp[::-1]; tm = t0 + (i0 + wp[:, 0]) / CFPS; ts = wp[:, 1] / CFPS
    rate, off = np.polyfit(tm, ts, 1)
    if not 0.9 < rate < 1.1: rate = 1.0; off = float(np.median(ts - tm))
    cost = float(D[-1, wp[-1, 1]] / max(1, len(wp)))
    return float(rate), float(off + rate * a), cost


def sim_along(Cm, t0, Cs, rate, s_a, a, ts):
    """Cosine similarity of the mix chroma to the song placed by the linear map, at mix times ts."""
    im = np.clip(((ts - t0) * CFPS).astype(int), 0, Cm.shape[1] - 1)
    js = ((s_a + (ts - a) * rate) * CFPS).astype(int); ok = (js >= 0) & (js < Cs.shape[1])
    out = np.zeros(len(ts))
    X = Cm[:, im]; Y = Cs[:, np.clip(js, 0, Cs.shape[1] - 1)]
    out = (X * Y).sum(0) / (np.linalg.norm(X, axis=0) * np.linalg.norm(Y, axis=0) + 1e-9)
    out[~ok] = 0.0
    k = int(3 * CFPS) | 1
    return np.convolve(out, np.ones(k) / k, mode='same')


def crossover(Cm, t0, A, Bt, b):
    ts = np.arange(max(t0, b - 75), min(t0 + Cm.shape[1] / CFPS, b + 75), 1 / CFPS)
    if len(ts) < 60: return b, b, b
    sa = sim_along(Cm, t0, A['_c'], A['_rate'], A['_s0'], A['in_mix'], ts)
    sb = sim_along(Cm, t0, Bt['_c'], Bt['_rate'], Bt['_s0'], Bt['in_mix'], ts)
    d = sb - sa; cs = np.cumsum(d); score = -cs + (cs[-1] - cs)  # sum before (A wins) + sum after (B wins)
    lo = np.searchsorted(ts, b - 60); hi = max(lo + 1, np.searchsorted(ts, b + 60))
    k = lo + int(np.argmax(score[lo:hi])); tc = float(ts[k])

    def edge(s, present_after):
        pre = s[(ts > tc - 60) & (ts < tc - 30)]; post = s[(ts > tc + 30) & (ts < tc + 60)]
        if len(pre) < 5 or len(post) < 5: return None
        th = 0.5 * (np.median(pre) + np.median(post))
        if present_after:  # B: walk back from tc while B is still above halfway
            j = k
            while j > 0 and s[j] > th and ts[j] > tc - 40: j -= 1
        else:
            j = k
            while j < len(s) - 1 and s[j] > th and ts[j] < tc + 40: j += 1
        return float(ts[j])
    ib = edge(sb, True); oa = edge(sa, False)
    ib = min(tc - 2, ib if ib is not None else tc - 8); oa = max(tc + 2, oa if oa is not None else tc + 8)
    return tc, max(ib, tc - 40), min(oa, tc + 40)


def process(job):
    mid = job['mix_id']
    for f in glob.glob(f'{W}/*'):
        if os.path.isfile(f): os.remove(f)
    PF.yt_turn()
    r = PF.run(f'yt-dlp -q -f bestaudio --no-playlist -o {W}/mix.audio "{job["audio_url"]}"', timeout=1800)
    a = glob.glob(f'{W}/mix.audio*')
    if not a:
        if ('not a bot' in r.stderr or '429' in r.stderr) and not canary(): raise PF.Busy(r.stderr[-200:])
        PF.gput(f'{B}/fit/{mid}.FAILED', 'mix download: ' + r.stderr[-400:]); return
    f32 = f'{W}/mix.f32'  # through a file: deckfit.load's pipe holds 2-3 copies of a 3 h mix (~1 GB each)
    PF.run(f'ffmpeg -v quiet -y -i {a[0]} -f f32le -ac 1 -ar {F.SR} {f32}', timeout=1800); os.remove(a[0])
    y = np.fromfile(f32, np.float32); os.remove(f32)
    beats = track_beats(onset_env(y))
    trs = [dict(t) for t in job['tracks'] if (t.get('title') or '').strip(' -–')]
    if len(trs) < 2: PF.gput(f'{B}/fit/{mid}.FAILED', 'tracklist: < 2 titled tracks'); return
    for k, t in enumerate(trs):  # tracklist spans: start -> next start
        t['in_mix'] = float(t.get('t_start', t['in_mix']))
        t['out_mix'] = float(trs[k + 1].get('t_start', trs[k + 1]['in_mix'])) if k + 1 < len(trs) else len(y) / F.SR
        t['_prior'] = [t['in_mix'], t['out_mix']]
    job5 = dict(job, beats=[round(float(x), 3) for x in beats], tracks=trs)
    n = len(trs) - 1
    pick = list(range(n)) if n <= MAXT else sorted({round(k * (n - 1) / (MAXT - 1)) for k in range(MAXT)})
    out = {'mix_id': mid, 'host': PF.HOST, 'windows': {},
           'v5': {'dj': job['dj'], 'genres': job.get('genres'), 'title': job.get('title'), 'labels': job.get('labels'),
                  'n_beats': int(len(beats)), 'tracks': {}}}
    songs = {}; prepped = set()
    for i in pick:
        A, Bt = trs[i], trs[i + 1]
        for k in [k for k in songs if k not in (i, i + 1)]: del songs[k]
        for k, t in enumerate(trs):  # each placed song's power frames are ~40 MB: keep only this change's two
            if k not in (i, i + 1): t.pop('_S', None); t.pop('_c', None)
        try:
            for j, t in ((i, A), (i + 1, Bt)):
                if j in songs: continue
                if j not in prepped:
                    prepped.add(j)
                    q = t['title'] if ' - ' in t['title'] or not t.get('artist') else f"{t['artist']} - {t['title']}"
                    t['id'] = search(q); t['_ok'] = False
                    p = fetch(t['id']) if t['id'] else None
                    if p:
                        ys = F.load(p); t['duration'] = round(len(ys) / F.SR, 2)
                        a0, b0 = t['_prior']; c0 = max(0, a0 - 5); c1 = min(len(y) / F.SR, b0 + 75)
                        Cm = chroma(y[int(c0 * F.SR): int(c1 * F.SR)]); t['_c'] = chroma(ys)
                        m = dtw_map(Cm, c0, t['_c'], a0, b0)
                        if m:
                            t['_rate'], t['_s0'], t['_cost'] = m; t['_ok'] = True
                            t['_S'] = F.stft_pow(ys)
                        del ys, Cm
                    out['v5']['tracks'][str(j)] = {'q': q, 'id': t['id'], 'prior': t['_prior'],
                                                   'rate': round(t.get('_rate', 0), 4), 's0': round(t.get('_s0', 0), 2),
                                                   'dtw_cost': round(t.get('_cost', 0), 4)}
                songs[j] = t.get('_S') if t.get('_ok') else None
            if songs[i] is None or songs[i + 1] is None:
                out['windows'][str(i)] = {'error': 'song download/align'}; continue
            b = Bt['_prior'][0]
            c0 = max(0, b - 80); c1 = min(len(y) / F.SR, b + 80); Cm = chroma(y[int(c0 * F.SR): int(c1 * F.SR)])
            tc, ib, oa = crossover(Cm, c0, A, Bt, b)
            # the aligned job the v4 window code expects: in/out points in mix and song time, the played tempo
            W5 = {}
            for nm, t, im, om in (('A', A, A['_prior'][0], oa), ('B', Bt, ib, Bt['_prior'][1])):
                st = lambda x, t=t: t['_s0'] + (x - t['in_mix']) * t['_rate']
                bt = beats[(beats >= im) & (beats <= om)]
                W5[nm] = {'id': f'trk{i if nm == "A" else i + 1}', 'in_mix': im, 'out_mix': om, 'in_trk': st(im),
                          'out_trk': st(om), 'bpm_mix': float(60 / np.median(np.diff(bt))) if len(bt) > 8 else None}
            j5 = {'tracks': [W5['A'], W5['B']], 'beats': job5['beats']}
            w = PF.window(j5, 0, y, {W5['A']['id']: songs[i], W5['B']['id']: songs[i + 1]})
            w['v5'] = {'prior_boundary': b, 'crossover': round(tc, 2), 'b_in': round(ib, 2), 'a_out': round(oa, 2),
                       'bpm_mix': W5['A']['bpm_mix'], 'rate': [round(A['_rate'], 4), round(Bt['_rate'], 4)]}
            out['windows'][str(i)] = w
        except PF.Busy:
            raise
        except Exception as e:
            out['windows'][str(i)] = {'error': repr(e)[:300]}
    p = f'{W}/fit.json'; open(p, 'w').write(json.dumps(out, separators=(',', ':')))
    if os.environ.get('ONLY'): shutil.copy(p, os.path.expanduser(f'~/probe_{mid}.json'))
    else: PF.run(f'gcloud storage cp {p} {B}/fit/{mid}.json')
    ok = sum(1 for w in out['windows'].values() if 'error' not in w)
    print('DONE', mid, ok, len(out['windows']), flush=True)


def main():
    jobs = [json.loads(l) for l in open(os.path.expanduser(os.environ.get('JOBS', '~/jobs_v5.jsonl')))]
    if int(os.environ.get('REV', 0)): jobs = jobs[::-1]
    if os.environ.get('ONLY'):
        for job in jobs:
            if job['mix_id'] in os.environ['ONLY'].split(','): process(job)
        return
    for job in jobs:
        mid = job['mix_id']
        if PF.gexists(f'{B}/fit/{mid}.json') or PF.gexists(f'{B}/fit/{mid}.FAILED'): continue
        if not PF.gput(f'{B}/fitclaim/{mid}', f'{PF.HOST} {time.time()}', nomatch=True): continue
        try: process(job)
        except PF.Busy as e: print('BUSY', mid, e, flush=True); PF.run(f'gcloud storage rm {B}/fitclaim/{mid}'); time.sleep(600)
        except Exception as e: print('FAIL', mid, e, flush=True); PF.gput(f'{B}/fit/{mid}.FAILED', repr(e)[:1000])
    print('ALLDONE', flush=True)


if __name__ == '__main__': main()
