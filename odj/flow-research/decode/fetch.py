# fetch.py cands.json outdir : yt-dlp originals by search, then htdemucs them (4 parallel)
import sys, json, os, subprocess, re
from concurrent.futures import ThreadPoolExecutor
cands = json.load(open(sys.argv[1])); od = sys.argv[2]; os.makedirs(od, exist_ok=True)
env = dict(os.environ, PATH=os.path.expanduser('~/.deno/bin') + ':' + os.environ['PATH'])
def slug(c): return re.sub(r'[^A-Za-z0-9]+', '_', c['artist'] + '-' + c['title'])[:80]
def get(c):
    s = slug(c); w = f'{od}/{s}.wav'
    if not os.path.exists(w):
        q = f"ytsearch1:{c['artist']} {c['title']}"
        subprocess.run([os.path.expanduser('~/v/bin/yt-dlp'), '-q', '-f', 'bestaudio', '-x', '--audio-format', 'wav',
                        '--match-filter', 'duration < 720', '-o', f'{od}/{s}.%(ext)s', q], env=env, timeout=600)
    if os.path.exists(w) and not os.path.exists(f'{od}/htdemucs/{s}/vocals.wav'):
        subprocess.run([os.path.expanduser('~/v/bin/demucs'), '-n', 'htdemucs', '-j', '1', '-o', od, w],
                       env=dict(env, OMP_NUM_THREADS='4'), capture_output=True)
    c['slug'] = s; c['ok'] = os.path.exists(f'{od}/htdemucs/{s}/vocals.wav')
    print(s, c['ok'], flush=True); return c
with ThreadPoolExecutor(4) as ex: res = list(ex.map(get, cands))
json.dump(res, open(sys.argv[1], 'w'), indent=1)
