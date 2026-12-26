#!/usr/bin/env python3
"""List Mixcloud mixes with tracklists, by tag or search, for Flow's transition training.

Stdlib only. Writes one JSON object per mix (JSON Lines). See README.md.
"""

import argparse
import json
import re
import sys
import time
import urllib.parse
import urllib.request

API = "https://api.mixcloud.com"
QUERY = "https://app.mixcloud.com/graphql"
AGENT = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0"
LISTED = (
    "query($user:String!,$slug:String!){cloudcastLookup(lookup:{username:$user,slug:$slug})"
    "{name audioLength description sections{__typename ... on TrackSection{artistName songName startSeconds}}}}"
)
VERSION = {"mix", "remix", "edit", "version", "dub", "vip", "rework", "bootleg", "feat", "live", "extended", "instrumental"}
LABEL = {"records", "recordings", "rcrds", "music", "label", "recs"}
PLACEHOLDER = {"title", "artist", "unknown", "id", "unknown artist", "-"}
CLOCK = r"(\d{1,2}:\d{2}(?::\d{2})?)"


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": AGENT})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.load(r)


def ask(query, variables):
    body = json.dumps({"query": query, "variables": variables}).encode()
    req = urllib.request.Request(QUERY, body, {"User-Agent": AGENT, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.load(r)


def seconds(clock):
    n = 0
    for part in clock.split(":"):
        n = n * 60 + int(part)
    return n


def drop_label(title):
    m = re.search(r"\s*([\[(])([^\[\]()]*)[\])]$", title)
    if not m or not title[: m.start()].strip():
        return title
    words = set(re.split(r"\W+", m.group(2).lower()))
    if words & VERSION:
        return title
    if m.group(1) == "[" or words & LABEL:
        return title[: m.start()].strip()
    return title


def notes(text):
    """The same reading of a mix's notes as the app's (crates/net/src/mixcloud.rs `notes`)."""
    tracks, numbered = [], False
    for line in (text or "").splitlines():
        line = line.strip().lstrip("-*•>#").strip()
        if not line or "http" in line or "www." in line:
            continue
        start = None
        m = re.match(r"^[\[(]?" + CLOCK + r"[\])]?\s*[-–—|.]?\s*", line)
        if m:
            start, line = seconds(m.group(1)), line[m.end():]
        m = re.match(r"^(\d{1,3})[.):]\s+|^(0\d{0,2})\s+[-–]?\s*", line)
        number = None
        if m:
            number, line = int(m.group(1) or m.group(2)), line[m.end():]
        if number == 1 and numbered and tracks:
            break
        numbered |= number is not None
        m = re.search(r"\s*[\[(@|–-]?\s*" + CLOCK + r"[\])]?$", line)
        if m and m.start() > 0:
            start = start if start is not None else seconds(m.group(1))
            line = line[: m.start()].strip()
        parts = re.split(r" (?:-|–|—|--) ", line, maxsplit=1)
        if len(parts) != 2:
            continue
        artist, title = parts[0].strip(), drop_label(parts[1].strip())
        if 0 < len(artist) <= 80 and 0 < len(title) <= 80 and not title.endswith(":"):
            tracks.append({"artist": artist, "title": title, "start": start})
    return tracks if len(tracks) >= 3 else []


def tracklist(key):
    user, slug = [urllib.parse.unquote(p) for p in key.strip("/").split("/", 1)]
    c = ask(LISTED, {"user": user, "slug": slug})["data"]["cloudcastLookup"] or {}
    sections = [
        {"artist": "" if s["artistName"].strip().lower() in PLACEHOLDER else s["artistName"].strip(), "title": s["songName"].strip(), "start": s.get("startSeconds")}
        for s in c.get("sections") or []
        if s.get("__typename") == "TrackSection" and (s.get("songName") or "").strip()
    ]
    if sections:
        return c, sections, "sections"
    return c, notes(c.get("description")), "notes"


def mixes(tags, searches, per, kind):
    """Mix keys from tag pages and searches, each paged until `per` are had."""
    seen = set()
    sources = [f"{API}/discover/{urllib.parse.quote(t)}/{kind}/?limit=100" for t in tags]
    sources += [f"{API}/search/?q={urllib.parse.quote(q)}&type=cloudcast&limit=100" for q in searches]
    for url in sources:
        got = 0
        while url and got < per:
            page = get(url)
            for m in page.get("data", []):
                if m["key"] not in seen:
                    seen.add(m["key"])
                    got += 1
                    yield m
            url = page.get("paging", {}).get("next")
            time.sleep(0.5)


def main():
    a = argparse.ArgumentParser(description=__doc__)
    a.add_argument("--tag", action="append", default=[], help="tag slug, e.g. greek, greek-music, jersey-club")
    a.add_argument("--search", action="append", default=[], help="search words")
    a.add_argument("--per", type=int, default=200, help="mixes looked at per tag or search")
    a.add_argument("--kind", default="popular", choices=["popular", "latest"])
    a.add_argument("--least", type=int, default=8, help="fewest tracks a kept mix lists")
    a.add_argument("--timed", action="store_true", help="keep only mixes whose tracks all have start times")
    a.add_argument("--out", default="-", help="JSON Lines file, or - for stdout")
    a.add_argument("--sleep", type=float, default=1.0, help="seconds between tracklist queries")
    o = a.parse_args()
    if not o.tag and not o.search:
        o.tag = ["greek", "greek-music", "laika", "entexno"]
    out = sys.stdout if o.out == "-" else open(o.out, "a", encoding="utf-8")
    kept = looked = 0
    for m in mixes(o.tag, o.search, o.per, o.kind):
        looked += 1
        try:
            c, tracks, source = tracklist(m["key"])
        except Exception as e:  # one bad mix must not end the crawl
            print(f"skip {m['key']}: {e}", file=sys.stderr)
            continue
        time.sleep(o.sleep)
        if len(tracks) < o.least or (o.timed and any(t["start"] is None for t in tracks)):
            continue
        kept += 1
        row = {
            "key": m["key"].strip("/"),
            "url": m.get("url"),
            "name": c.get("name") or m.get("name"),
            "maker": (m.get("user") or {}).get("username"),
            "seconds": c.get("audioLength") or m.get("audio_length"),
            "plays": m.get("play_count"),
            "tags": [t["name"] for t in m.get("tags", [])],
            "source": source,
            "timed": sum(t["start"] is not None for t in tracks),
            "tracks": tracks,
        }
        out.write(json.dumps(row, ensure_ascii=False) + "\n")
        out.flush()
    print(f"kept {kept} of {looked} mixes", file=sys.stderr)


if __name__ == "__main__":
    main()
