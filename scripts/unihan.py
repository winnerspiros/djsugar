"""Builds the readings of Chinese and Japanese characters that crates/net/src/latin.rs spells in Latin letters.

Source: Unihan_Readings.txt and Unihan_OtherMappings.txt out of https://www.unicode.org/Public/UCD/latest/ucd/Unihan.zip
(Unicode Character Database, Unicode License v3, https://www.unicode.org/license.txt). Treat the download as
untrusted: unzip it into an empty folder of its own, run `python3 -I scripts/unihan.py <that folder>`, then cargo fmt.

Writes crates/net/src/han.rs and crates/net/src/hanzi.bin:
- hanzi.bin: one little-endian u16 per character of U+3400..U+4DBF then U+4E00..U+9FFF, the index (from 1) into
  SYLLABLES of its first kMandarin reading without tones, 0 where it has none.
- han.rs: SYLLABLES, and KANJI, the Joyo and Jinmeiyo kanji sorted with the one reading the app gives each:
  in katakana an on reading, in hiragana a kun one (kana as Unihan's kJapanese field writes them).
"""

import os
import sys
import unicodedata

RANGES = [(0x3400, 0x4DBF), (0x4E00, 0x9FFF)]
SMALL = set("ゃゅょャュョぁぃぅぇぉァィゥェォ")


def fields(folder, names):
    out = {}
    for file in ("Unihan_Readings.txt", "Unihan_OtherMappings.txt"):
        with open(os.path.join(folder, file), encoding="utf-8") as f:
            for line in f:
                if line.startswith("U+"):
                    cp, name, value = line.rstrip("\n").split("\t", 2)
                    if name in names:
                        out.setdefault(name, {})[int(cp[2:], 16)] = value
    return out


def toneless(reading):
    plain = "".join(c for c in unicodedata.normalize("NFD", reading) if not unicodedata.combining(c))
    return plain.replace("ü", "u").lower()


def morae(kana):
    return sum(1 for c in kana if c not in SMALL)


def katakana(c):
    return 0x30A1 <= ord(c) <= 0x30FA


def choose(readings):
    """One reading for a kanji in a name: a one-mora on reading, else a short kun one, else the first on one."""
    ons = [r for r in readings if all(katakana(c) for c in r)]
    kuns = [r for r in readings if all(0x3041 <= ord(c) <= 0x3096 for c in r)]
    for r in ons:
        if morae(r) == 1:
            return r
    for r in kuns:
        if morae(r) <= 2:
            return r
    return (ons or kuns or [None])[0]


def main(folder, root):
    data = fields(folder, {"kMandarin", "kJapanese", "kJoyoKanji", "kJinmeiyoKanji"})
    syllables = sorted({toneless(v.split()[0]) for v in data["kMandarin"].values()})
    index = {s: i + 1 for i, s in enumerate(syllables)}
    table = bytearray()
    for lo, hi in RANGES:
        for cp in range(lo, hi + 1):
            v = data["kMandarin"].get(cp)
            table += (index[toneless(v.split()[0])] if v else 0).to_bytes(2, "little")
    kanji = {}
    for name in ("kJoyoKanji", "kJinmeiyoKanji"):
        for cp, value in data[name].items():
            # A Jinmeiyo entry may point at its form in the main block ("2010:U+5A1B").
            for part in value.split():
                if ":U+" in part:
                    cp = int(part.split(":U+")[1], 16)
            reading = choose(data["kJapanese"].get(cp, "").split())
            if reading:
                kanji[cp] = reading
    src = os.path.join(root, "crates", "net", "src")
    with open(os.path.join(src, "hanzi.bin"), "wb") as f:
        f.write(table)
    lines = [
        "// Made by scripts/unihan.py out of the Unicode Unihan database (Unicode License v3); do not edit.",
        "",
        "/// Mandarin syllables without tones; hanzi.bin holds each character's index into them, from 1.",
        "pub(crate) static SYLLABLES: [&str; %d] = [" % len(syllables),
    ]
    row = "   "
    for s in syllables:
        item = ' "%s",' % s
        if len(row) + len(item) > 120:
            lines.append(row)
            row = "   "
        row += item
    lines.append(row)
    lines.append("];")
    lines.append("")
    lines.append("/// Joyo and Jinmeiyo kanji with a reading for names: on readings in katakana, kun ones in hiragana.")
    lines.append("pub(crate) static KANJI: [(char, &str); %d] = [" % len(kanji))
    row = "   "
    for cp in sorted(kanji):
        item = " ('%s', \"%s\")," % (chr(cp), kanji[cp])
        if len(row) + len(item) > 120:
            lines.append(row)
            row = "   "
        row += item
    lines.append(row)
    lines.append("];")
    with open(os.path.join(src, "han.rs"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print("%d syllables, %d hanzi bytes, %d kanji" % (len(syllables), len(table), len(kanji)))


if __name__ == "__main__":
    main(sys.argv[1], os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
