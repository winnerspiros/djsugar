# watch.py: build candidate pool from shazam jsonl files, fetch+separate new ones continuously
import json, glob, time, os, sys
sys.argv = ['fetch', '/dev/null', 'orig']
os.chdir(os.path.expanduser('~/w'))
import importlib.util
from concurrent.futures import ThreadPoolExecutor
spec = importlib.util.spec_from_file_location('f', os.path.expanduser('~/fetch_lib.py')); f = importlib.util.module_from_spec(spec); spec.loader.exec_module(f)
ex = ThreadPoolExecutor(4); seen = {}
while True:
    hits = {}
    for p in glob.glob('shz_*.jsonl'):
        for l in open(p):
            r = json.loads(l)
            if r.get('title'): hits.setdefault(r['key'], {'artist': r['artist'], 'title': r['title'], 'key': r['key'], 'hits': []})['hits'].append([r.get('src','full'), r['t'], r.get('offset')])
    for k, c in hits.items():
        if k not in seen: seen[k] = ex.submit(f.get, c)
    out = []
    for k, c in hits.items():
        fu = seen[k]
        if fu.done():
            try: c.update(fu.result())
            except Exception as e: c['ok'] = False
        out.append(c)
    json.dump(out, open('cands.json.tmp', 'w'), indent=1); os.replace('cands.json.tmp', 'cands.json')
    time.sleep(20)
