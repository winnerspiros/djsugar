# Skins and the app's own files

## Files and folders

Every file format the app owns is a zip with a text file inside that says what it is.

| Extension | What it holds | Marker inside | Folder |
|---|---|---|---|
| `.djsskin` | a skin | `skin.txt` | `skins/dj` or `skins/player` |
| `.djspack` | many items of the formats above | `pack.txt` | `packs` (items go to their own folders) |
| `.sugarmixpack` | a ready mix from Prepare | `project.sugarmix` | `mixes` |
| `.djscon` | a controller mapping | `controller.txt` | `controllers` |

The user's things live under the app's data folder, one folder for each kind:
`skins/dj`, `skins/player`, `packs`, `mixes`, `sets`, `effects`, `samples`, `lights`, `screens`, `controllers`,
`recordings`, `exports`, `songs` and `lyrics`. Settings > Collection > MY FILES shows each folder with a count of what is in it. It also
lists any file that was skipped, with the reason, and has an Open button (desktop) and Import.

- **songs**: audio files put here join the library on the next scan, beside the music folders already chosen.
- **lyrics**: `.lrc` (timed by line or by word), `.txt`, `.srt` and `.vtt` files join the song whose file has the
  same name, or that is named `artist - title`, or whose `[ar:]`/`[ti:]` tags match. Lyrics put or changed here win
  over those found online. Lyrics the app keeps or the DJ edits are copied here as `<song file name>.lrc`.
- **Import** (or opening a file from the system, or sharing it to the app on Android) checks the file with its
  format's reader and puts it in its folder. Files with no name are recognised by the marker inside.
- **Dropped in by hand** (file manager, USB): the file is checked the same way on the next scan. A bad file is listed
  as skipped and is never loaded.
- **Dragged onto the window** (Linux): each file is taken in as Import does.
- **On Android** the folders show in the Files app and every file picker under *DJ Sugar*, to add to, rename, delete
  and copy from. Open on a folder's row shows it there. Over USB, copy through the Files app: the computer sees only
  shared storage.
- Tap a folder's name in MY FILES to list its files, each with Export.
- On Linux, macOS, iOS, Windows and Android the system is told the app opens these types. Each type is a
  `application/vnd.djsugar.*` MIME type, and on Apple systems a `com.djsugar.*` UTI.

## `.djsskin`

A zip (stored or deflated) holding `skin.txt` and an optional preview picture. It holds data only: no scripts, no
shaders, no links. Keys the app does not know are ignored and listed as notes.

`skin.txt` uses `key = value` lines under `[section]` headings, with `#` starting a comment. Text after ` #` on a
value line is a comment too; quote a value that has a `#` in it.

```
name = Mint
[dj]
accent = #3fb
background = rgb(0, 20, 30)
```

Those four lines are a complete skin: every key it leaves out stays as Default has it. To start a skin with every key
listed and commented, go to Settings > Appearance and use **Export the DJ skin** while Default is worn.

### Top-level keys

| Key | Value |
|---|---|
| `format` | `1`. A skin with a higher format asks the user to update the app. |
| `min_app` | the oldest app version it needs, e.g. `0.2` |
| `name`, `author`, `version` | text (up to 48, 64 and 16 letters) |
| `part` | `dj`, `player` or `both` (the default); also decides which `skins/` folder it goes in |
| `[images] preview` | a PNG, JPEG or WebP file inside the zip, any size; shown shrunk to 256 px |

### `[dj]` and `[player]`

| Key | Range | Meaning |
|---|---|---|
| `black` | `off`, `greys`, `dark` | `greys` draws dark greys pure black; `dark` draws any dark fill black |
| `corner_radius` | 0 to 2 | times the app's own corner rounding |
| `line_weight` | 0.5 to 2 | times the app's own line and border widths |
| `font_scale` | 0.9 to 1.15 | times the app's own text sizes |

Colours can be written as `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `0xrrggbb`, `rgb()`, `rgba()`, `hsl()` or
`hsla()` (`%` and `deg` both work), or as `black`, `white`, `red`, `green` or `blue`. Alpha is read but not used: each
slot keeps the transparency the app draws it with. A value that does not parse is left at Default and noted.

DJ colour slots: `background`, `well`, `panel`, `control`, `raised`, `pressed`, `border`, `separator`, `text`, `dim`,
`faint`, `accent`, `automix`, `deck.a` to `deck.d`, `stem.drums`, `stem.bass`, `stem.other`, `wave.low`, `wave.mid`,
`wave.high`, `wave.top`, `meter.low`, `meter.mid`, `meter.high`, `good`, `bad`, `warn`.

Player colour slots: `background`, `panel`, `text`, `soft`, `faint`.

The full list, with Default's values and what each slot colours, is `res/skins/default/skin.txt`.

## Built-in skins

`res/skins/default/skin.txt` (Default), `res/skins/oled/skin.txt` (True OLED) and `res/skins/donut/skin.txt`
(Sugar Donut) are packed and read by the same
loader as installed skins. A test checks that Default's file equals the app's own colours. If a skin cannot be read,
the app falls back to those same colours, so a failed load still looks like Default. A test writes each
built-in as a `.djsskin` (Sugar Donut with its `preview.png`) into the folder named by `DJSUGAR_PACK_SKINS`; the
website's downloads are made that way.

## Safety

- **Zip:** at most 256 entries, 24 MB unpacked per file and 64 MB in total for a skin (512 entries, 256 MB and
  512 MB for a pack). The sizes are read from the zip's directory before anything is unpacked, and inflating stops at
  the declared size. A size that does not match, or a bad CRC, rejects the file.
- **Rejected outright:** names with `..`, a leading `/`, `\`, drive letters or control characters; links; encrypted
  entries; split or ZIP64 archives; duplicate names; compression methods other than stored and deflate.
- **Pictures:** PNG, JPEG or WebP only. The size is read from the header first, and anything over 8192 px on a side or
  160 MB to decode is rejected. Decoding runs on its own thread; a panic, or taking longer than 3 seconds, is treated
  as a bad picture.
- **Values:** sizes are clamped to the ranges above. Text, names and manifests are cut to fixed lengths, and nothing
  in a skin can panic the app. Fuzz tests feed random and mangled bytes to the zip reader, the manifest parser and the
  skin loader.
- **Readability:** text colours are moved until they reach 4.5:1 contrast against every background of their part;
  marks and controls are held to 3:1. Where Default's own contrast is lower (its faint hints), Default's contrast is
  the floor instead.
- **Safe mode:** when a skin of the user's is worn, a mark is written, and it is cleared after 240 frames have drawn.
  If the app closes before that, the next launch wears Default and says so. A chosen skin that no longer reads also
  falls back to Default with a message. **Back to Default** in Settings > Appearance is always there.
- **Packs:** each item is checked by its own format's reader. Items that cannot be installed are listed as skipped
  with the reason; packs inside packs are not opened. Installing is all-or-nothing: files are written next to their
  destination and moved in, and anything they replace is put back if any step fails. An item that would replace an
  installed one is left unticked.

## Live edits

On a computer, the skin being worn is reread whenever its file changes. If an edit breaks it, the last good version
stays on screen and the error is shown.

## Not yet

A logo and deck backgrounds as pictures, and fonts, are not read from skins yet; only the preview picture is.
