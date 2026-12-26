#!/usr/bin/env python3
"""Parse Kworb Spotify Greece daily totals and today's chart into kworb.json.

Usage: greek_kworb.py RAW_DIR  (reads gr_daily_totals.html, gr_daily.html)
Writes RAW_DIR/kworb.json: rank, artist, title, spotify id, days, peak, total streams.
"""
import html
import json
import re
import sys

ROW = re.compile(r"<tr>(.*?)</tr>", re.S)
LINK = re.compile(r'<a href="\.\./(artist|track)/([A-Za-z0-9]+)\.html">(.*?)</a>')
CELL = re.compile(r"<td[^>]*>(.*?)</td>", re.S)


def num(s):
    s = re.sub(r"[^0-9]", "", s)
    return int(s) if s else 0


def rows(path, totals):
    text = open(path, encoding="utf-8").read()
    body = text.split("<tbody>", 1)[-1]
    for m in ROW.finditer(body):
        cells = CELL.findall(m.group(1))
        links = LINK.findall(m.group(1))
        tracks = [x for x in links if x[0] == "track"]
        artists = [html.unescape(x[2]) for x in links if x[0] == "artist"]
        artist_ids = [x[1] for x in links if x[0] == "artist"]
        if not tracks or not artists:
            continue
        nums = [c for c in cells if "<a" not in c and "(x" not in c]
        if totals:  # Days, T10, Pk, PkStreams, Total
            days, _t10, peak, _pks, total = (num(c) for c in nums[:5])
        else:  # Pos, P+, Days, Pk, Streams, Streams+, 7Day, 7Day+, Total
            days, peak, total = num(nums[2]), num(nums[3]), num(nums[-1])
        yield {
            "artist": artists[0],
            "artist_id": artist_ids[0],
            "feat": artists[1:],
            "title": html.unescape(tracks[0][2]),
            "spotify": tracks[0][1],
            "days": days,
            "peak": peak,
            "streams": total,
        }


def main(raw):
    songs = {}
    for name, totals in (("gr_daily_totals.html", True), ("gr_daily.html", False)):
        for r in rows(f"{raw}/{name}", totals):
            r["on_chart_now"] = not totals
            old = songs.get(r["spotify"])
            if old:
                old["on_chart_now"] |= r["on_chart_now"]
            else:
                songs[r["spotify"]] = r
    out = sorted(songs.values(), key=lambda r: -r["streams"])
    for i, r in enumerate(out, 1):
        r["rank"] = i
    json.dump(out, open(f"{raw}/kworb.json", "w"), ensure_ascii=False, indent=0)
    print(len(out), "songs;", out[0])


if __name__ == "__main__":
    main(sys.argv[1])
