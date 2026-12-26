#!/usr/bin/env python3
"""Greek mix tracklists from Mixcloud's open API (YouTube asked this host to sign in).

Usage: greek_mixes.py RAW_DIR  -> RAW_DIR/mixes/mixes.jsonl: id, title, description, tracks [[artist, title]].
"""
import json
import os
import sys
import time
import urllib.parse
import urllib.request

QUERIES = ["kapsoura", "kapsourotragouda", "greek kapsoura mix", "greek trap mix", "greek rap mix", "greek drill mix",
           "greek club mix", "greek party mix", "laika mix", "greek laiko mix", "greek mix 2024", "greek mix 2025",
           "ellinika mix", "greek wedding mix", "bouzoukia mix", "greek hits mix", "greek pop mix", "tsifteteli mix"]


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": "djsugar-flow-research/1.0"})
    for attempt in range(3):
        try:
            with urllib.request.urlopen(req, timeout=20) as r:
                return json.load(r)
        except Exception:
            time.sleep(3 + attempt * 5)
    return None


def main(raw):
    os.makedirs(f"{raw}/mixes", exist_ok=True)
    keys = {}
    for q in QUERIES:
        for page in range(2):
            v = get(f"https://api.mixcloud.com/search/?type=cloudcast&limit=40&offset={page * 40}&q=" + urllib.parse.quote(q))
            for x in (v or {}).get("data", []):
                keys.setdefault(x["key"], x["name"])
            time.sleep(0.5)
    path = f"{raw}/mixes/mixes.jsonl"
    done = {json.loads(l)["id"] for l in open(path, encoding="utf-8")} if os.path.exists(path) else set()
    with open(path, "a", encoding="utf-8") as out:
        for key, name in keys.items():
            if key in done:
                continue
            v = get("https://api.mixcloud.com" + key) or {}
            time.sleep(0.5)
            tracks = [[(s.get("track") or {}).get("artist", {}).get("name", ""), (s.get("track") or {}).get("name", "")]
                      for s in v.get("sections", []) if s.get("track")]
            out.write(json.dumps({"id": key, "title": name, "description": v.get("description", ""), "tracks": tracks,
                                  "tags": [t["name"] for t in v.get("tags", [])]}, ensure_ascii=False) + "\n")
    print(len(keys), "mixes")


if __name__ == "__main__":
    main(sys.argv[1])
