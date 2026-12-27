# enrich.py (Oracle): catalogue facts per track id for a jobs file. Cached, resumable.
# Deezer (keyless): ISRC, year, bpm, gain, album genres, explicit. MusicBrainz by ISRC: tags/genres (1 req/s).
# LRCLIB: synced lyrics. Usage: python3 -I enrich.py JOBS.jsonl CACHE.jsonl
import json, sys, os, re, time, threading, urllib.request, urllib.parse
from concurrent.futures import ThreadPoolExecutor
JOBS, CACHE = sys.argv[1], sys.argv[2]
UA = {'User-Agent': 'djsugar-flow-research/0.1 (winnerspiros@users.noreply.github.com)'}

def get(u, tries=3):
    for k in range(tries):
        try:
            with urllib.request.urlopen(urllib.request.Request(u, headers=UA), timeout=20) as r: return json.loads(r.read())
        except urllib.error.HTTPError as e:
            if e.code in (400, 404): return None
            time.sleep(2 + 3 * k)
        except Exception: time.sleep(2 + 3 * k)
    return None

def split(title):
    t = re.sub(r'\s*\[[^\]]*\]\s*$', '', title).strip()
    t = re.sub(r'^\s*\[[^\]]*\]\s*', '', t).strip()
    a, _, s = t.partition(' - ')
    return (a.strip(), s.strip()) if s else ('', t)

done = {}
if os.path.exists(CACHE):
    for l in open(CACHE): r = json.loads(l); done[r['id']] = r
want = {}
for l in open(JOBS):
    for t in json.loads(l)['tracks']: want[t['id']] = t
out = open(CACHE, 'a'); album_g = {}; lastmb = [0]; mbl = threading.Lock(); wl = threading.Lock()
def one(tid):
    t = want[tid]
    art, tit = split(t['title']); r = {'id': tid, 'artist': art, 'title': tit}
    core = re.sub(r'\s*\((?:original|extended|club)[^)]*\)', '', tit, flags=re.I)
    s = get('https://api.deezer.com/search?' + urllib.parse.urlencode({'q': f'artist:"{art}" track:"{core}"', 'limit': 3}))
    hit = (s or {}).get('data') or []
    if not hit:
        s = get('https://api.deezer.com/search?' + urllib.parse.urlencode({'q': f'{art} {core}', 'limit': 3})); hit = (s or {}).get('data') or []
    if hit:
        h = hit[0]; d = get(f'https://api.deezer.com/track/{h["id"]}') or {}
        r.update(deezer_id=h['id'], dz_title=h.get('title'), dz_artist=(h.get('artist') or {}).get('name'), isrc=d.get('isrc'),
                 year=(d.get('release_date') or '')[:4] or None, bpm=d.get('bpm') or None, gain=d.get('gain'),
                 explicit=d.get('explicit_lyrics'), dur=d.get('duration'))
        alb = (d.get('album') or {}).get('id')
        if alb:
            if alb not in album_g:
                a = get(f'https://api.deezer.com/album/{alb}') or {}
                album_g[alb] = ([g['name'] for g in ((a.get('genres') or {}).get('data') or [])], a.get('label'), a.get('release_date'))
            r['genres_dz'], r['label'], rd = album_g[alb]
            if rd and not r.get('year'): r['year'] = rd[:4]
    if r.get('isrc'):
        with mbl:
            time.sleep(max(0, 1.1 - (time.time() - lastmb[0]))); lastmb[0] = time.time()
        m = get(f'https://musicbrainz.org/ws/2/isrc/{r["isrc"]}?inc=tags+genres&fmt=json')
        recs = (m or {}).get('recordings') or []
        if recs:
            tg = {}
            for x in recs[0].get('genres', []) + recs[0].get('tags', []): tg[x['name']] = tg.get(x['name'], 0) + x.get('count', 1)
            r['mbid'] = recs[0]['id']; r['tags_mb'] = sorted(tg, key=lambda k: -tg[k])[:8]
    q = {'artist_name': r.get('dz_artist') or art, 'track_name': r.get('dz_title') or core}
    if r.get('dur'): q['duration'] = r['dur']
    L = get('https://lrclib.net/api/get?' + urllib.parse.urlencode(q), tries=2)
    if L:
        r['instrumental'] = L.get('instrumental')
        if L.get('syncedLyrics'): r['lrc'] = L['syncedLyrics']
        elif L.get('plainLyrics'): r['lyrics_plain'] = True
    with wl: out.write(json.dumps(r, ensure_ascii=False) + '\n'); out.flush()
with ThreadPoolExecutor(6) as ex: list(ex.map(one, [k for k in want if k not in done]))
print('enriched', len(want))
