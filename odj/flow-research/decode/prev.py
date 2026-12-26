import asyncio, json, sys
from shazamio import Shazam
keys = sys.argv[1:]
async def m():
    s = Shazam(); out = {}
    for k in keys:
        try:
            t = await asyncio.wait_for(s.track_about(track_id=int(k)), 30)
            uri = None
            for a in (t.get('hub') or {}).get('actions') or []:
                if a.get('uri', '').startswith('http') and ('.m4a' in a['uri'] or 'audio' in a['uri']): uri = a['uri']
            out[k] = {'title': t.get('title'), 'artist': t.get('subtitle'), 'preview': uri}
        except Exception as e: out[k] = {'err': repr(e)[:100]}
        print(k, out[k], flush=True)
    json.dump(out, open('previews.json', 'w'), indent=1)
asyncio.run(m())
