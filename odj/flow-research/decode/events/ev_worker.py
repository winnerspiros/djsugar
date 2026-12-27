# ev_worker.py (GCP spot VM): per mix, fetch SoundCloud audio, separate +-60 s around each song change with
# htdemucs (shifts 0), and write per-bar raw features to gs://B/events/feats/<mix_id>.json.
# Events are built from these on the Oracle box by events.py, so derivation rules can change without re-decoding.
import os, sys, json, subprocess, time, glob, shutil, socket
import numpy as np, librosa, soundfile as sf
B = 'gs://djsugar-flow-recreate/events'
W = os.path.expanduser('~/w'); os.makedirs(W, exist_ok=True)
DEMUCS = os.path.expanduser('~/v/bin/demucs'); HOST = socket.gethostname(); NCPU = os.cpu_count()
HALF = float(os.environ.get('HALF', 60)); MAXT = int(os.environ.get('MAXT', 10)); SR = 22050
STEMS = ['vocals', 'drums', 'bass', 'other']

def run(c, check=True):
    r = subprocess.run(c, shell=True, capture_output=True, text=True)
    if check and r.returncode: raise RuntimeError(f'{c[:160]}: {r.stderr[-400:]}')
    return r
def gexists(u): return run(f'gcloud storage ls {u}', False).returncode == 0
def gput(u, txt, nomatch=False):
    p = f'{W}/_put'; open(p, 'w').write(txt)
    return run(f'gcloud storage cp {"--if-generation-match=0 " if nomatch else ""}{p} {u}', False).returncode == 0

def bands(y):
    S = np.abs(librosa.stft(y, n_fft=2048, hop_length=512)) ** 2
    f = librosa.fft_frequencies(sr=SR, n_fft=2048)
    lo, mi, hi = S[f < 150].sum(0), S[(f >= 150) & (f < 4000)].sum(0), S[f >= 4000].sum(0)
    cen = librosa.feature.spectral_centroid(S=np.sqrt(S), sr=SR)[0]
    roll = librosa.feature.spectral_rolloff(S=np.sqrt(S), sr=SR, roll_percent=0.9)[0]
    chroma = librosa.feature.chroma_stft(S=S, sr=SR)
    return lo, mi, hi, cen, roll, chroma

def per_bar(fr_t, x, edges, agg=np.mean):
    out = []
    for a, b in zip(edges, edges[1:]):
        m = (fr_t >= a) & (fr_t < b)
        out.append(float(agg(x[..., m], axis=-1)) if m.any() and x.ndim == 1 else (agg(x[..., m], axis=-1).round(3).tolist() if m.any() else None))
    return out

def db(v): return [None if x is None else round(float(10 * np.log10(x + 1e-10)), 1) for x in v]

def window(job, i, mix_audio):
    A, Bt = job['tracks'][i], job['tracks'][i + 1]
    c = (Bt['in_mix'] + A['out_mix']) / 2
    w0 = max(0.0, c - HALF); w1 = min(job['duration'], c + HALF)
    d = f'{W}/win'; shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
    run(f'ffmpeg -v quiet -y -ss {w0:.2f} -t {w1 - w0:.2f} -i {mix_audio} -ac 2 -ar 44100 {d}/mix.wav')
    run(f'OMP_NUM_THREADS={NCPU} {DEMUCS} -n htdemucs -d cpu --shifts 0 --overlap 0.1 -o {d}/sep {d}/mix.wav')
    sd = glob.glob(f'{d}/sep/htdemucs/*')[0]
    y, _ = librosa.load(f'{d}/mix.wav', sr=SR, mono=True)
    hop_t = 512 / SR
    lo, mi, hi, cen, roll, chroma = bands(y)
    ft = np.arange(len(lo)) * hop_t + w0
    onset = librosa.onset.onset_strength(y=y, sr=SR, hop_length=512)
    # bars from the mix beat grid, phase anchored on B's first matched beat (bar 0 = B audible)
    bt = np.array(job['beats']); k0 = Bt['in_beat_mix']
    idx = [k for k in range(k0 % 4, len(bt), 4) if w0 <= bt[k] <= w1]
    edges = [float(bt[k]) for k in idx]
    if len(edges) < 8: return None
    bar0 = (idx[0] - k0) // 4
    f = {'w0': round(w0, 2), 'w1': round(w1, 2), 'bar0': int(bar0), 'edges': [round(e, 3) for e in edges],
         'lo': db(per_bar(ft, lo, edges)), 'mid': db(per_bar(ft, mi, edges)), 'hi': db(per_bar(ft, hi, edges)),
         'cen': [None if v is None else round(v) for v in per_bar(ft, cen, edges)],
         'roll': [None if v is None else round(v) for v in per_bar(ft, roll, edges)],
         'chroma': per_bar(ft, chroma, edges),
         'onset_max': [None if v is None else round(v, 2) for v in per_bar(ft[:len(onset)], onset[:len(ft)], edges, np.max)],
         'onset_mean': [None if v is None else round(v, 2) for v in per_bar(ft[:len(onset)], onset[:len(ft)], edges)]}
    # beat-level broadband rms for cut / echo shape (energy after each beat, 4 per bar)
    rms = librosa.feature.rms(y=y, hop_length=512)[0]; rt = np.arange(len(rms)) * hop_t + w0
    bb = [float(bt[k]) for k in range(len(bt)) if w0 <= bt[k] <= w1]
    f['beat_t'] = [round(b, 3) for b in bb]; f['beat_rms'] = db(per_bar(rt, rms ** 2, bb))
    for s in STEMS:
        ys, _ = librosa.load(f'{sd}/{s}.wav', sr=SR, mono=True)
        r2 = librosa.feature.rms(y=ys, hop_length=512)[0] ** 2; t2 = np.arange(len(r2)) * hop_t + w0
        f[s] = db(per_bar(t2, r2, edges))
        if s == 'vocals': f['vocals_beat'] = db(per_bar(t2, r2, bb))
        if s == 'bass':
            S2 = np.abs(librosa.stft(ys, n_fft=2048, hop_length=512)) ** 2
            f['bass_chroma'] = per_bar(np.arange(S2.shape[1]) * hop_t + w0, librosa.feature.chroma_stft(S=S2, sr=SR), edges)
    # key/tempo-ish local stats: chroma of A-only and B-only stretches
    shutil.rmtree(d, ignore_errors=True)
    return f

def process(job):
    mid = job['mix_id']; a = f'{W}/mix.audio'
    for p in glob.glob(f'{W}/mix.audio*'): os.remove(p)
    t0 = time.time()
    r = run(f'yt-dlp -q -f bestaudio --no-playlist -o {a} "{job["audio_url"]}"', False)
    if r.returncode or not glob.glob(f'{W}/mix.audio*'):
        gput(f'{B}/feats/{mid}.FAILED', 'download: ' + r.stderr[-500:]); return
    a = glob.glob(f'{W}/mix.audio*')[0]
    dl = time.time() - t0
    n = len(job['tracks']) - 1
    pick = list(range(n)) if n <= MAXT else sorted({round(k * (n - 1) / (MAXT - 1)) for k in range(MAXT)})
    out = {'mix_id': mid, 'host': HOST, 'half_s': HALF, 'windows': {}, 'dl_s': round(dl)}
    for i in pick:
        try:
            w = window(job, i, a)
            if w: out['windows'][str(i)] = w
        except Exception as e:
            out['windows'][str(i)] = {'error': str(e)[:300]}
    out['proc_s'] = round(time.time() - t0)
    p = f'{W}/feats.json'; open(p, 'w').write(json.dumps(out, separators=(',', ':')))
    run(f'gcloud storage cp {p} {B}/feats/{mid}.json')
    print('DONE', mid, len(out['windows']), out['proc_s'], flush=True)

def main():
    run(f'gcloud storage cp {B}/jobs/{os.environ.get("JOBS", "jobs_pilot.jsonl")} {W}/jobs.jsonl')
    jobs = [json.loads(l) for l in open(f'{W}/jobs.jsonl')]
    if int(os.environ.get('REV', 0)): jobs = jobs[::-1]
    for job in jobs:
        mid = job['mix_id']
        if gexists(f'{B}/feats/{mid}.json') or gexists(f'{B}/feats/{mid}.FAILED'): continue
        if not gput(f'{B}/claim/{mid}', f'{HOST} {time.time()}', nomatch=True): continue
        try: process(job)
        except Exception as e: print('FAIL', mid, e, flush=True); gput(f'{B}/feats/{mid}.FAILED', str(e)[:1000])
    print('ALLDONE', flush=True)

if __name__ == '__main__': main()
