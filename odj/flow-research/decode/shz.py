# shazam scan: shz.py in.wav out.jsonl step clip [t0 t1]
import sys, json, asyncio, subprocess, os, soundfile as sf
from shazamio import Shazam
src, out, step, clip = sys.argv[1], sys.argv[2], float(sys.argv[3]), float(sys.argv[4])
info = sf.info(src); dur = info.duration
t0 = float(sys.argv[5]) if len(sys.argv) > 5 else 0; t1 = float(sys.argv[6]) if len(sys.argv) > 6 else dur
done = set()
if os.path.exists(out):
    for l in open(out): done.add(json.loads(l)['t'])
async def one(sh, t, sem):
    async with sem:
        tmp = f'/tmp/shz_{os.getpid()}_{t}.ogg'
        subprocess.run(['ffmpeg','-v','quiet','-y','-ss',str(t),'-t',str(clip),'-i',src,'-ac','1','-ar','16000',tmp])
        r = None
        for a in range(3):
            try:
                r = await sh.recognize(tmp); break
            except Exception as e:
                await asyncio.sleep(3 + 3*a)
        os.remove(tmp)
        tr = (r or {}).get('track') or {}
        m = ((r or {}).get('matches') or [{}])[0]
        rec = {'t': t, 'title': tr.get('title'), 'artist': tr.get('subtitle'), 'key': tr.get('key'),
               'offset': m.get('offset'), 'skew': m.get('timeskew'), 'fskew': m.get('frequencyskew')}
        with open(out, 'a') as f: f.write(json.dumps(rec) + '\n')
async def main():
    sh = Shazam(); sem = asyncio.Semaphore(4)
    ts = []; t = t0
    while t + clip <= t1 + 0.01:
        if round(t, 2) not in done: ts.append(round(t, 2))
        t += step
    await asyncio.gather(*[one(sh, t, sem) for t in ts])
asyncio.run(main())
