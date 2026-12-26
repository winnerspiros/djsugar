#!/usr/bin/env python3
"""Build flow-train/data/greek_facts.json and greek_set_prior.json from the raw Greek data.

Usage: greek_facts.py RAW_DIR OUT_DIR
RAW_DIR holds kworb.json, deezer.jsonl, lrclib.jsonl, everynoise/*.html, rebetiko_corpus.json,
lyra_raw.tsv and mixes/mixes.jsonl (see greek_kworb.py, greek_lookup.py, GREEK_PRIOR.md).
Text is transliterated to plain ASCII; keys use norm(), mirrored by greek.rs.
"""
import collections
import csv
import glob
import html
import json
import os
import re
import sys
import unicodedata

# Greek to Latin, close to ELOT 743; digraphs first.
DIGRAPHS = {"ου": "ou", "αι": "ai", "ει": "ei", "οι": "oi", "μπ": "b", "ντ": "d", "γκ": "gk", "γγ": "ng", "τσ": "ts", "τζ": "tz"}
LETTERS = dict(zip("αβγδεζηθικλμνξοπρσςτυφχψω", "a v g d e z i th i k l m n x o p r s s t y f ch ps o".split()))


def translit(s):
    s = unicodedata.normalize("NFD", s.lower())
    s = "".join(c for c in s if unicodedata.category(c) != "Mn")
    for k, v in DIGRAPHS.items():
        s = s.replace(k, v)
    return "".join(LETTERS.get(c, c) for c in s)


def norm(s):
    """Lowercase ASCII letters and digits only, after dropping (...) / [...] and ' - remix' style tails."""
    s = re.sub(r"[(\[].*?[)\]]", "", translit(s))
    s = re.split(r"\s-\s|\sfeat\.?\s|\sft\.?\s", s)[0]
    return "".join(c for c in s if c.isascii() and c.isalnum())


def ascii_text(s):
    return "".join(c for c in translit(s) if c.isascii()).strip()


# Spotify micro-genre (everynoise page) to Flow genre; earlier entries win for artists in several.
EVERYNOISE = [
    ("greekdrill", "drill"), ("greektrap", "trap"), ("greekundergroundrap", "hiphop"), ("greekhiphop", "hiphop"),
    ("rebetiko", "rebetiko"), ("nisiotika", "folk"), ("greekfolk", "folk"), ("entehno", "entexno"),
    ("laiko", "laiko"), ("greekhouse", "club"), ("greekpop", "pop"), ("cypriotpop", "pop"),
    ("greekindie", "rock"), ("greekrock", "rock"), ("greekpunk", "rock"), ("greekmetal", "rock"),
    ("greekdowntempo", "entexno"), ("greekjazz", "entexno"), ("greekguitar", "entexno"),
    ("greekcontemporaryclassical", "entexno"),
]
# Deezer album genre to Flow genre for artists outside the Greek lists.
DEEZER = {"Rap/Hip Hop": "hiphop", "Dance": "club", "Electro": "club", "Pop": "pop", "Reggae": "reggae",
          "Latin Music": "reggaeton", "R&B": "pop", "Rock": "rock", "Alternative": "rock"}

# Dance names (transliterated stems) to meter in eighths-per-bar style: 9 = 9/8, 7 = 7/8, 4 = even.
DANCES = [("zeimpek", "zeibekiko", 9), ("zeibek", "zeibekiko", 9), ("aptalik", "zeibekiko", 9),
          ("karsilam", "karsilamas", 9), ("kalamatian", "kalamatianos", 7), ("syrt", "syrtos", 7),
          ("tsamik", "tsamikos", 3), ("tsifteteli", "tsifteteli", 4), ("chasapik", "hasapiko", 2),
          ("chasaposerv", "hasaposerviko", 2), ("hasapik", "hasapiko", 2), ("mpalos", "balos", 2),
          ("balos", "balos", 2), ("sousta", "sousta", 2), ("kioutsek", "tsifteteli", 4), ("kiotsek", "tsifteteli", 4),
          ("valsaki", "waltz", 3), ("tagko", "tango", 4)]

# Felt tempo bands per genre (BPM) and whether the analysed value is often doubled (half-time feel).
BANDS = {
    "trap": (65, 80, "half"), "drill": (69, 73, "half"), "hiphop": (85, 98, "same"), "pop": (95, 130, "same"),
    "laiko": (85, 130, "same"), "kapsoura": (60, 85, "same"), "entexno": (70, 120, "same"),
    "rebetiko": (60, 130, "same"), "folk": (100, 150, "same"), "reggae": (60, 80, "double"),
    "reggaeton": (90, 108, "same"), "club": (120, 128, "same"), "rock": (90, 140, "same"),
}


def dance_of(text):
    t = norm(text)
    for stem, name, meter in DANCES:
        if stem in t:
            return name, meter
    return None, None


def everynoise(raw):
    by_id, by_name = {}, {}
    for page, genre in EVERYNOISE:
        path = f"{raw}/everynoise/{page}.html"
        if not os.path.exists(path):
            continue
        text = open(path, encoding="utf-8").read()
        for name, sid in re.findall(r'class="genre scanme"[^>]*>([^<]+)<a class=navlink href="artistprofile\.html\?id=(\w+)"', text):
            by_id.setdefault(sid, (genre, page))
            by_name.setdefault(norm(html.unescape(name)), (genre, page))
    return by_id, by_name


def jsonl(path):
    if not os.path.exists(path):
        return {}
    return {r["key"]: r for r in map(json.loads, open(path, encoding="utf-8"))}


def felt(bpm, genre):
    if not bpm:
        return None
    lo, hi, _ = BANDS.get(genre, (60, 180, "same"))
    best = min((bpm * f for f in (0.5, 1.0, 2.0)), key=lambda x: 0 if lo <= x <= hi else min(abs(x - lo), abs(x - hi)))
    return round(best, 1)


TIMED = re.compile(r"^\s*(?:\d+[.)]\s*)?\(?\[?(\d{1,2}:\d{2}(?::\d{2})?)\]?\)?\s*[-|.]?\s*(.+?)\s*$")
PLAIN = re.compile(r"^\s*(?:\d{1,3}[.)]\s+)(.+?)\s*$")


def tracklist(mix):
    """(artist, title) in play order: Mixcloud's sections, else 'Artist - Title' rows of the description."""
    if mix.get("tracks"):
        return [tuple(t) for t in mix["tracks"] if t[0] and t[1]]
    out = []
    for line in (mix.get("description") or "").splitlines():
        m = TIMED.match(line) or PLAIN.match(line)
        if not m:
            continue
        body = m.groups()[-1]
        parts = re.split(r"\s+[-\u2013\u2014]\s+", body, maxsplit=1)
        if len(parts) == 2 and parts[0] and parts[1]:
            out.append((parts[0], parts[1]))
    return out


def build(raw, out_dir):
    kworb = json.load(open(f"{raw}/kworb.json", encoding="utf-8"))
    dz, lrc = jsonl(f"{raw}/deezer.jsonl"), jsonl(f"{raw}/lrclib.jsonl")
    by_id, by_name = everynoise(raw)
    songs, artist_genre = {}, {}

    def put(artist, title, row):
        key = norm(artist) + "|" + norm(title)
        if norm(title) and key not in songs:
            songs[key] = row

    # Kapsoura comes from the mixes that call themselves so: a song played in one is a kapsoura.
    mixes = [json.loads(l) for l in open(f"{raw}/mixes/mixes.jsonl", encoding="utf-8")] if os.path.exists(f"{raw}/mixes/mixes.jsonl") else []
    kapsoura = set()
    for m in mixes:
        if re.search(r"kapsour|καψουρ|ballad|μπαλαντ", ((m.get("title") or "") + " ".join(m.get("tags", []))).lower()):
            for a, t in tracklist(m):
                kapsoura.add(norm(a) + "|" + norm(t))

    for r in kworb:
        genre, sub = by_id.get(r["artist_id"]) or by_name.get(norm(r["artist"])) or (None, None)
        greek = genre is not None
        d = dz.get(r["spotify"], {})
        if not genre:
            genre = next((DEEZER[g] for g in d.get("genres", []) if g in DEEZER), "intl")
        key = norm(r["artist"]) + "|" + norm(r["title"])
        dance, meter = dance_of(r["title"])
        if key in kapsoura and genre in ("laiko", "pop", "entexno"):
            genre = "kapsoura"
        if dance == "zeibekiko" and genre in ("laiko", "pop"):
            genre = "kapsoura"
        artist_genre.setdefault(norm(r["artist"]), genre)
        bpm = d.get("bpm") or None
        lyr = lrc.get(r["spotify"])
        row = {
            "artist": ascii_text(r["artist"]), "title": ascii_text(r["title"]), "genre": genre,
            "sub": sub or "", "greek": greek, "rank": r["rank"], "peak": r["peak"], "days": r["days"],
            "meter": meter or (4 if genre in ("trap", "drill", "hiphop", "pop", "club", "reggaeton", "reggae") else None),
            "dance": dance, "bpm": round(bpm, 1) if bpm else None, "felt_bpm": felt(bpm, genre), "key": None,
            "year": int(d["date"][:4]) if d.get("date", "")[:4].isdigit() and d["date"][:4] != "0000" else None,
            "label": ascii_text(d.get("label", "")) or None, "isrc": d.get("isrc") or None,
            "synced": lyr.get("synced") if lyr else None,
        }
        put(r["artist"], r["title"], row)

    # Songs played in the mixes, by artists the genre lists know.
    for m in mixes:
        for a, t in tracklist(m):
            genre, sub = by_name.get(norm(a)) or (None, None)
            if not genre:
                continue
            key = norm(a) + "|" + norm(t)
            dance, meter = dance_of(t)
            if (key in kapsoura and genre in ("laiko", "pop", "entexno")) or (dance == "zeibekiko" and genre == "laiko"):
                genre = "kapsoura"
            put(a, t, {"artist": ascii_text(a), "title": ascii_text(t), "genre": genre, "sub": sub, "greek": True,
                       "meter": meter or (4 if genre in ("trap", "drill", "hiphop", "pop", "club") else None), "dance": dance})

    # Kapsoura canon lists (neopolis.gr top 15, pillowfights.gr 25): artist, title, year per line.
    canon = f"{raw}/kapsoura_canon.tsv"
    for line in open(canon, encoding="utf-8") if os.path.exists(canon) else []:
        artist, title, year = line.rstrip("\n").split("\t")
        songs.pop(norm(artist) + "|" + norm(title), None)
        put(artist, title, {"artist": ascii_text(artist), "title": ascii_text(title), "genre": "kapsoura",
                            "sub": "kapsoura", "greek": True, "meter": 4, "year": int(year)})
        artist_genre.setdefault(norm(artist), "laiko")

    reb = json.load(open(f"{raw}/rebetiko_corpus.json", encoding="utf-8"))["RECORDS"]
    for r in reb:
        dance, meter = dance_of(r.get("dance") or "")
        put(r.get("singer") or "", r["name"], {
            "artist": ascii_text(r.get("singer") or ""), "title": ascii_text(r["name"]), "genre": "rebetiko",
            "sub": "rebetiko", "greek": True, "meter": meter, "dance": dance, "year": r.get("year") or None,
        })
    for r in csv.DictReader(open(f"{raw}/lyra_raw.tsv", encoding="utf-8"), delimiter="\t"):
        g = r["genres"].split("|")
        genre = "rebetiko" if "Rebetiko" in g else "laiko" if "Laiko" in g else "folk"
        dance, meter = dance_of(r["id"])
        put("", r["id"].replace("-", " "), {
            "artist": "", "title": r["id"].replace("-", " "), "genre": genre, "sub": "|".join(g).lower(),
            "greek": True, "meter": meter, "dance": dance,
        })

    # Only what Flow reads ships (the repo caps files at 2 MB); names live on in `k`.
    keep = ("k", "isrc", "genre", "sub", "meter", "dance", "bpm", "felt_bpm", "key", "rank", "year", "synced")
    rows = []
    for key, row in songs.items():
        row["k"] = key
        rows.append({k: row[k] for k in keep if row.get(k) not in (None, "", [])})
    json.dump({"version": 1, "source": "flow-train/scripts/greek_facts.py", "songs": rows},
              open(f"{out_dir}/greek_facts.json", "w"), separators=(",", ":"), ensure_ascii=True)
    prior = set_prior(mixes, songs, {**{k: v[0] for k, v in by_name.items()}, **artist_genre})
    json.dump(prior, open(f"{out_dir}/greek_set_prior.json", "w"), indent=1, ensure_ascii=True)
    c = collections.Counter
    print("songs", len(rows), "genres", dict(c(r["genre"] for r in rows)))
    print("meters", dict(c(r.get("meter") for r in rows)), "dances", dict(c(r.get("dance") for r in rows)))
    print("synced", sum(1 for r in rows if r.get("synced")), "looked up", len(lrc), "isrc", sum(1 for r in rows if r.get("isrc")),
          "bpm", sum(1 for r in rows if r.get("bpm")), "year", sum(1 for r in rows if r.get("year")))
    print("mixes", prior["mixes"], "placed", prior["placed"], "pairs", sum(sum(v.values()) for v in prior["pairs"].values()))


# How each genre pair is crossed (research rules, DATASETS_GREEK.md): blend only on one even grid.
TECH = {"blend": {("trap", "drill"), ("drill", "trap"), ("trap", "trap"), ("drill", "drill"), ("pop", "pop"),
                  ("club", "club"), ("pop", "club"), ("club", "pop"), ("reggaeton", "reggaeton"), ("hiphop", "hiphop"),
                  ("laiko", "laiko"), ("reggae", "reggaeton"), ("reggaeton", "reggae")}}
BLEND_BARS = {"trap": (4, 8), "drill": (4, 8), "hiphop": (8, 16), "pop": (8, 16), "club": (16, 32), "laiko": (4, 8),
              "reggaeton": (4, 8), "reggae": (2, 4), "kapsoura": (0, 1), "rebetiko": (0, 1), "folk": (0, 2),
              "entexno": (2, 4), "rock": (4, 8), "intl": (8, 16)}
WAVES = {"kapsoura": (3, 6), "rebetiko": (1, 3), "folk": (3, 8), "trap": (4, 10), "drill": (2, 6), "pop": (4, 10),
         "laiko": (4, 10), "hiphop": (3, 8), "club": (4, 12), "reggaeton": (3, 6), "reggae": (2, 5), "entexno": (2, 5)}


def technique(a, b):
    if (a, b) in TECH["blend"]:
        return "blend"
    if b == "kapsoura":
        return "vocal_intro"
    if a in ("kapsoura", "rebetiko", "folk") or b in ("rebetiko", "folk"):
        return "cut"
    if a in ("trap", "drill") or b in ("trap", "drill"):
        return "echo"
    return "cut"


def set_prior(mixes, songs, artist_genre):
    pairs = collections.defaultdict(collections.Counter)
    runs = collections.defaultdict(list)
    used, placed = 0, 0
    for m in mixes:
        names = tracklist(m)
        seq = []
        for a, t in names:
            row = songs.get(norm(a) + "|" + norm(t))
            g = row["genre"] if row else artist_genre.get(norm(a))
            if g:
                seq.append(g)
        if len(seq) < 3:
            continue
        used, placed = used + 1, placed + len(seq)
        for x, y in zip(seq, seq[1:]):
            pairs[x][y] += 1
        run = 1
        for x, y in zip(seq, seq[1:]):
            if x == y:
                run += 1
            else:
                runs[x].append(run)
                run = 1
        runs[seq[-1]].append(run)
    genres = sorted(set(BLEND_BARS) | set(pairs))
    odds = {}
    for a in genres:
        row = pairs.get(a, {})
        # Laplace smoothing plus the research rule: stay in the wave, or move to its bridge.
        rule = {"kapsoura": "laiko", "laiko": "pop", "pop": "laiko", "trap": "drill", "drill": "trap",
                "rebetiko": "laiko", "folk": "laiko", "hiphop": "trap", "reggae": "reggaeton", "club": "pop"}
        base = {b: 1.0 + 4.0 * (b == a) + 2.0 * (rule.get(a) == b) for b in genres}
        total = sum(base.values()) + sum(row.values())
        odds[a] = {b: round((base[b] + row.get(b, 0)) / total, 4) for b in genres}
    def wave(g):
        r = sorted(runs.get(g, []))
        lo, hi = WAVES.get(g, (2, 8))
        if len(r) >= 5:
            lo, hi = max(lo, r[len(r) // 4]), max(lo + 1, min(hi * 2, r[3 * len(r) // 4]))
        return {"min": lo, "max": hi, "seen": len(r)}
    return {
        "version": 1, "source": "flow-train/scripts/greek_facts.py", "mixes": used, "placed": placed,
        "odds": odds, "pairs": {a: dict(v) for a, v in pairs.items()},
        "technique": {a: {b: technique(a, b) for b in genres} for a in genres},
        "blend_bars": {g: list(v) for g, v in BLEND_BARS.items()},
        "waves": {g: wave(g) for g in genres},
        "tempo": {g: {"lo": lo, "hi": hi, "analysed": feel} for g, (lo, hi, feel) in BANDS.items()},
        "whole": ["kapsoura", "rebetiko"],
        "odd_ratio": 1.5,
    }


if __name__ == "__main__":
    build(sys.argv[1], sys.argv[2])
