# shz2.py clipdir out.jsonl part nparts : sequential shazam over clip files (name = src_t.ogg)
import sys, json, asyncio, os, glob, time
from shazamio import Shazam
d, out, part, n = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
done = set()
if os.path.exists(out):
    for l in open(out): done.add(json.loads(l)['clip'])
files = sorted(glob.glob(d + '/*.ogg'))
files = [f for i, f in enumerate(files) if i % n == part and os.path.basename(f) not in done]
# interleave mix first
files.sort(key=lambda f: (not os.path.basename(f).startswith('mix'), f))
async def main():
    sh = Shazam()
    for f in files:
        t = time.time()
        try: r = await asyncio.wait_for(sh.recognize(f), 40)
        except Exception as e: r = {'err': repr(e)[:80]}
        tr = r.get('track') or {}; m = (r.get('matches') or [{}])[0]
        b = os.path.basename(f)[:-4]; src, ts = b.rsplit('_', 1)
        rec = {'clip': os.path.basename(f), 'src': src, 't': float(ts), 'title': tr.get('title'), 'artist': tr.get('subtitle'),
               'key': tr.get('key'), 'offset': m.get('offset'), 'skew': m.get('timeskew'), 'err': r.get('err'), 'dt': round(time.time() - t, 1)}
        with open(out, 'a') as fo: fo.write(json.dumps(rec) + '\n')
        print(rec, flush=True)
        if r.get('err'): await asyncio.sleep(20)
asyncio.run(main())
