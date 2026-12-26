#!/usr/bin/env python3
"""Look up the top Kworb Greece songs on Deezer (ISRC, year, label, BPM) and LRCLIB
(synced lyrics). MusicBrainz answered 503 busy from this host, so Deezer stands in. Resumable: answers are cached as JSON lines.

Usage: greek_lookup.py RAW_DIR [TOP=500] [deezer|lrclib]
"""
import json
import os
import sys
import time
import urllib.parse
import urllib.request

UA = "djsugar-flow-research/1.0 (https://github.com/winnerspiros/djsugar)"


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "application/json"})
    for attempt in range(3):
        try:
            with urllib.request.urlopen(req, timeout=20) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return None
            time.sleep(2 + attempt * 3)
        except Exception:
            time.sleep(2 + attempt * 3)
    return None


def cache(path):
    done = {}
    if os.path.exists(path):
        for line in open(path, encoding="utf-8"):
            row = json.loads(line)
            done[row["key"]] = row
    return done


def q(s):
    return s.replace('"', "").replace("\\", "")


def norm(s):
    return "".join(c for c in s.lower() if c.isalnum())


def deezer(song):
    """ISRC, release date, label, album genres and BPM (0 when Deezer has none)."""
    time.sleep(0.15)
    v = get("https://api.deezer.com/search?" + urllib.parse.urlencode({"q": f'{song["artist"]} {song["title"]}', "limit": 5}))
    hits = (v or {}).get("data") or []
    want = norm(song["artist"])
    hit = next((h for h in hits if norm(h["artist"]["name"]) == want), None)
    if not hit:
        return {}
    track = get(f"https://api.deezer.com/track/{hit['id']}") or {}
    album = get(f"https://api.deezer.com/album/{hit['album']['id']}") or {}
    return {
        "deezer": hit["id"],
        "isrc": hit.get("isrc", ""),
        "duration": hit.get("duration"),
        "date": track.get("release_date") or album.get("release_date", ""),
        "bpm": track.get("bpm") or 0,
        "gain": track.get("gain"),
        "label": album.get("label", ""),
        "genres": [g["name"] for g in ((album.get("genres") or {}).get("data") or [])],
    }


def lrclib(song):
    args = urllib.parse.urlencode({"artist_name": song["artist"], "track_name": song["title"]})
    v = get("https://lrclib.net/api/search?" + args) or []
    a, t = norm(song["artist"]), norm(song["title"])
    same = [h for h in v if a in norm(h.get("artistName") or "") and t == norm(h.get("trackName") or "")]
    hit = next((h for h in same if h.get("syncedLyrics")), same[0] if same else None)
    if not hit:
        return {"synced": False, "plain": False}
    synced = hit.get("syncedLyrics") or ""
    return {
        "synced": bool(synced),
        "plain": bool(hit.get("plainLyrics")),
        "duration": hit.get("duration"),
        "lrclib_id": hit.get("id"),
        "first_line_s": first_time(synced),
        "lines": synced.count("\n") + 1 if synced else 0,
    }


def first_time(lrc):
    for line in lrc.splitlines():
        if line.startswith("[") and "]" in line and line.split("]", 1)[1].strip():
            mm, ss = line[1:].split("]")[0].split(":")
            return round(int(mm) * 60 + float(ss), 2)
    return None


def run(raw, top, what):
    songs = json.load(open(f"{raw}/kworb.json", encoding="utf-8"))[:top]
    fn = deezer if what == "deezer" else lrclib
    path, done = f"{raw}/{what}.jsonl", cache(f"{raw}/{what}.jsonl")
    todo = [(s["spotify"], lambda s=s: fn(s)) for s in songs if s["spotify"] not in done]
    with open(path, "a", encoding="utf-8") as out:
        for n, (key, job) in enumerate(todo):
            row = job()
            row["key"] = key
            out.write(json.dumps(row, ensure_ascii=False) + "\n")
            out.flush()
            if n % 50 == 0:
                print(what, n, "/", len(todo), flush=True)
    print(what, "done", len(todo))


if __name__ == "__main__":
    run(sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 500, sys.argv[3] if len(sys.argv) > 3 else "deezer")
