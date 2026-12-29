# find_world2.py: cheap (no yt-dlp/JS) YouTube discovery of DJ mixes with timestamped tracklists.
# Search pages (filter: >20 min) -> watch page ytInitialData -> chapters (chapterRenderer) or description timestamps.
# usage: python3 find_world2.py OUT.jsonl     (appends; resumable by video id)
import json, os, re, sys, time, urllib.parse, urllib.request
OUT = sys.argv[1]
G = {
 'Trap': ['trap mix', 'trap dj set', 'trap festival set', 'rap trap mix dj', 'latin trap mix'],
 'Reggaeton': ['reggaeton mix', 'reggaeton dj set', 'perreo mix', 'reggaeton old school mix', 'reggaeton 2025 mix'],
 'Pop': ['pop mix dj', 'top 40 mix dj', 'pop party mix', 'pop remix mix dj set', 'mashup pop mix dj'],
 'Hip-Hop': ['hip hop mix dj', '90s hip hop mix', 'r&b mix dj', 'hip hop dj set', 'uk rap mix dj'],
 'Afrobeats': ['afrobeats mix', 'afrobeats dj set', 'amapiano mix', 'afro house mix dj set', 'naija mix dj'],
 'Latin': ['latin mix dj', 'salsa mix dj', 'bachata mix dj', 'cumbia mix dj', 'merengue mix dj'],
 'Greek Pop': ['greek pop mix', 'ελληνικα mix', 'greek party mix', 'ελληνικα ποπ mix', 'greek summer mix'],
 'Laiko': ['λαικα mix', 'greek laiko mix', 'μπουζουκι mix', 'ζεϊμπεκικα mix', 'ελληνικα λαικα dj set'],
 'Dancehall': ['dancehall mix', 'dancehall dj set', 'soca mix', 'reggae mix dj', 'dancehall 2025 mix'],
 'Bollywood': ['bollywood mix dj', 'bollywood party mix', 'bhangra mix dj', 'punjabi mix dj', 'desi mix dj set'],
 'Arabic': ['arabic mix dj', 'arabic party mix'], 'Turkish Pop': ['turkish pop mix dj', 'türkçe pop mix'],
 'K-Pop': ['kpop dj mix', 'kpop party mix'], 'Funk Brasileiro': ['baile funk mix', 'funk brasileiro mix dj'],
 'Moombahton': ['moombahton mix'], 'Balkan': ['balkan mix dj', 'balkan party mix'],
 'Kompa': ['kompa mix dj'], 'Kizomba': ['kizomba mix dj'], 'Bachata': ['bachata sensual mix dj'],
 'Phonk': ['phonk mix'], 'Jersey Club': ['jersey club mix'], 'Drill': ['drill mix dj'],
}
UA = {'User-Agent': 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131 Safari/537.36',
      'Accept-Language': 'en-US,en;q=0.9'}
TS = re.compile(r'^\s*[\[(]?((?:\d{1,2}:)?\d{1,2}:\d{2})[\])]?\s*[-–—.|):]*\s*(.+?)\s*$')
TS2 = re.compile(r'^\s*(?:\d{1,3}[.)]\s*)?(.+?)\s*[\[(]?((?:\d{1,2}:)?\d{1,2}:\d{2})[\])]?\s*$')

def get(u):
    for k in range(3):
        try: return urllib.request.urlopen(urllib.request.Request(u, headers=UA), timeout=30).read().decode('utf8', 'replace')
        except Exception: time.sleep(3)
    return ''

def secs(s):
    v = 0
    for x in s.split(':'): v = v * 60 + int(x)
    return v

def idata(h):
    i = h.find('var ytInitialData = ')
    if i < 0: return {}
    try: return json.JSONDecoder().raw_decode(h[i + 20:])[0]
    except Exception: return {}

def walk(o, key):
    if isinstance(o, dict):
        for k, v in o.items():
            if k == key: yield v
            yield from walk(v, key)
    elif isinstance(o, list):
        for v in o: yield from walk(v, key)

def search(q):
    d = idata(get('https://www.youtube.com/results?' + urllib.parse.urlencode({'search_query': q, 'sp': 'EgIYAg=='})))
    out = []
    for v in walk(d, 'videoRenderer'):
        lt = (v.get('lengthText') or {}).get('simpleText')
        if v.get('videoId') and lt: out.append((v['videoId'], secs(lt), ''.join(r.get('text', '') for r in v['title'].get('runs', []))))
    return out

def parse_desc(d):
    rows = []
    for l in (d or '').splitlines():
        m = TS.match(l)
        if m and len(re.sub(r'\W', '', m.group(2))) > 3: rows.append({'t': secs(m.group(1)), 'title': m.group(2)}); continue
        m = TS2.match(l)
        if m and len(re.sub(r'\W', '', m.group(1))) > 3: rows.append({'t': secs(m.group(2)), 'title': m.group(1)})
    return rows

def watch(vid):
    d = idata(get(f'https://www.youtube.com/watch?v={vid}'))
    chap = []
    for c in walk(d, 'chapterRenderer'):
        chap.append({'t': c.get('timeRangeStartMillis', 0) // 1000, 'title': (c.get('title') or {}).get('simpleText', '')})
    chap = list({c['t']: c for c in chap}.values())
    desc = next((x.get('content') for x in walk(d, 'attributedDescription') if isinstance(x, dict) and x.get('content')), '')
    ch = next((x for x in walk(d, 'videoOwnerRenderer')), {})
    name = ''.join(r.get('text', '') for r in (ch.get('title') or {}).get('runs', []))
    cid = next((x.get('browseId') for x in walk(ch, 'browseEndpoint')), None)
    return chap, desc, name, cid

seen = set()
if os.path.exists(OUT):
    for l in open(OUT): seen.add(json.loads(l)['id'])
f = open(OUT, 'a')
for g, qs in G.items():
    for q in qs:
        for vid, dur, title in search(q):
            if vid in seen or not 1200 <= dur <= 10800: continue
            seen.add(vid)
            chap, desc, name, cid = watch(vid)
            ds = parse_desc(desc)
            tl, src = (chap, 'youtube_chapters') if len(chap) >= len(ds) else (ds, 'youtube_description')
            f.write(json.dumps({'id': vid, 'genre_q': g, 'query': q, 'title': title, 'channel': name, 'channel_id': cid,
                                'duration': dur, 'tl': tl, 'tl_source': src}, ensure_ascii=False) + '\n'); f.flush()
            print(g, vid, len(tl), title[:50], flush=True)
            time.sleep(0.5)
