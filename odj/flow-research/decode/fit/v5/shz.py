# shz.py: build a tracklist for a YouTube mix by Shazam fingerprinting a 12 s clip every STEP s.
# Incremental + resumable: hits appended to OUTDIR/VID.hits.jsonl; final OUTDIR/VID.shz.json when complete.
# usage: python3 shz.py VIDEO_ID OUTDIR [STEP]
import asyncio, json, os, subprocess, sys, time
from shazamio import Shazam, HTTPClient
from aiohttp_retry import ExponentialRetry
vid, out = sys.argv[1], sys.argv[2]
STEP = int(sys.argv[3]) if len(sys.argv) > 3 else 45
CLIP = 12  # Shazam allows ~3 quick calls per IP then 429s: go sequential with adaptive backoff
os.makedirs(out, exist_ok=True)
au, hp = f'{out}/{vid}.m4a', f'{out}/{vid}.hits.jsonl'
if os.path.exists(f'{out}/{vid}.shz.json'): sys.exit(0)
if not os.path.exists(au):
    subprocess.run(['yt-dlp', '--cookies', os.path.expanduser('~/dj-bot/yt-cookies.txt'), '-q', '--no-warnings',
                    '-f', 'worstaudio', '-o', au, '--', vid], check=True)
dur = float(subprocess.check_output(['ffprobe', '-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0', au]))
done = {json.loads(l)['t'] for l in open(hp)} if os.path.exists(hp) else set()

async def main():
    sh = Shazam(http_client=HTTPClient(retry_options=ExponentialRetry(attempts=1))); gap = 8
    with open(hp, 'a') as f:
        for t in [t for t in range(5, int(dur) - CLIP, STEP) if t not in done]:
            b = subprocess.run(['ffmpeg', '-v', 'error', '-ss', str(t), '-t', str(CLIP), '-i', au, '-ac', '1', '-ar', '16000',
                                '-f', 'ogg', '-'], capture_output=True).stdout
            for k in range(8):
                try: r = await asyncio.wait_for(sh.recognize(b), 60); gap = max(6, gap * 0.9); break
                except Exception: gap = min(120, gap * 1.6); await asyncio.sleep(gap)
            else: continue
            tr = r.get('track') or {}
            f.write(json.dumps({'t': t, 'key': tr.get('key'), 'title': tr.get('title'), 'artist': tr.get('subtitle'),
                                'off': (r.get('matches') or [{}])[0].get('offset')}, ensure_ascii=False) + '\n'); f.flush()
            await asyncio.sleep(gap)
t0 = time.time(); asyncio.run(main())
hits = sorted((json.loads(l) for l in open(hp)), key=lambda h: h['t'])
want = len(range(5, int(dur) - CLIP, STEP))
if len({h['t'] for h in hits}) >= 0.9 * want:
    json.dump({'id': vid, 'duration': dur, 'step': STEP, 'hits': hits}, open(f'{out}/{vid}.shz.json', 'w'), ensure_ascii=False)
    os.remove(au)
print(vid, len(hits), '/', want, f'{time.time() - t0:.0f}s', flush=True)
