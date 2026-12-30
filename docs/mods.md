# Service mods: `.djsmod`

A `.djsmod` adds a streaming service to DJ Sugar **without code**. It is a zip holding two text files that
the app's own service engine reads (`crates/app/src/mods/service.rs`). The engine never runs anything from a
mod. It only asks the hosts the mod names, over HTTPS, and maps the JSON answers to songs.

| | |
|---|---|
| Extension | `.djsmod` |
| MIME type | `application/vnd.djsugar.mod` |
| Apple type | `com.djsugar.mod` |
| Installed to | `mods/<id>.djsmod` in the app's data folder |
| Size | at most 8 files, 32 KB each, 64 KB in all |

You install a mod by opening the file. It is routed through the same format table as skins and packs
(`crate::mods::formats`), and a `.djspack` may carry it as an item with `kind = service`. Installed mods are
listed under **Settings > Streaming > SERVICE MODS**, each with **Hide**, **Remove** and, when the mod needs a
key, **Paste key**.

A mod service is a registry entry just like a built-in service, so **Hide** cuts it the same way:
- its hosts are refused at the network gate (`sugar_net::gate`);
- Prepare stops asking it;
- songs already fetched from it stay on disk and show as "Unknown service".

**Remove** deletes the mod and its key.

## `mod.txt`

`key = value` lines (see `crate::mods::manifest`). Any key not listed below makes the mod refuse to install.

| Key | Needed | Meaning |
|---|---|---|
| `format` | no | `1` |
| `id` | yes | Up to 32 letters, digits and dashes. Installing a mod with an id already installed replaces it. |
| `name` | yes | Shown in Settings and on its songs (up to 40 characters). |
| `version` | yes | The mod's own version, shown in Settings. |
| `author` | no | Shown in Settings. |
| `kind` | yes | `service`, the only kind this build installs. |
| `min_app` | yes | The oldest DJ Sugar version it works with, e.g. `0.1.0`. Newer than this app means it is refused. |
| `gives` | yes | `search`, `audio`, or both, comma-separated. |
| `hosts` | yes | Up to 8 plain host names, comma-separated. A name also covers its subdomains. These are the **only** hosts the mod's asks and redirects may reach. |

## `service.txt`

Sections and keys follow. Any key not listed here is refused.

The templates fill in these values:

| Placeholder | Filled with |
|---|---|
| `{query}` | the search words |
| `{limit}` | the page size |
| `{offset}` | the first song of the page, counting from 0 |
| `{page}` | the page number, counting from 1 |
| `{id}` | the song's id |
| `{key}` | the user's key |
| `{=path}` | a value from the looked-up song (fetch headers only) |

Values that go into a query string are percent-encoded. A URL's host may not be a template.

| Key | Meaning |
|---|---|
| `[search] url` | `https://` URL on one of `hosts`. |
| `[search] param.<name>` | A query parameter, in the order written. |
| `[search] header.<name>` | A request header. `Host`, `Cookie` and `Content-Length` are refused. |
| `[search] list` | JSON path to the array of results; empty when the answer *is* the array. |
| `[search] paging` | `offset` (default) or `page`. |
| `[search] size` | Songs per page, 1 to 100 (default 20). |
| `[hit] id` | Path to the song's id. Ids that are not plain letters, digits, `-` or `_` are dropped, so an answer can never choose a file name. |
| `[hit] title`, `artist` | Paths. `a\|b` takes the first one present. |
| `[hit] duration`, `duration_as` | Path, written as `seconds` (default), `ms` or `clock` (`m:ss`, `h:mm:ss`). |
| `[hit] artwork` | Path to an `https://` picture. |
| `[hit] licence`, `licence_url`, `page` | Paths. Written into `<song>.licence.txt` beside each downloaded file, as attribution licences require. |
| `[fetch] url`, `param.*`, `header.*` | The song lookup, filled with `{id}`. When `file` is empty, this URL is the audio itself. |
| `[fetch] item` | Path to the song inside the lookup answer. |
| `[fetch] file` | Path, inside the item, to the audio's URL. It must be on one of `hosts`. |
| `[fetch] extension` | `mp3` (default), `ogg`, `opus`, `flac`, `m4a` or `wav`. |
| `[limits] per_minute` | At most this many asks a minute, 1 to 120 (default 30). |
| `[login] kind` | `none` (default) or `key`. |
| `[login] label`, `url` | What the key is called and where to get it, shown in the Settings row. |
| `[terms] text` | The service's terms, shown in Settings and in each licence file. |

JSON paths are dotted: `files.0.download_url`. A number steps into an array.

### What the engine enforces

- Every address must be HTTPS on a declared host, and so must every redirect. Redirects are followed by hand,
  at most 3; one off-host is refused.
- Each ask goes through the network gate, so a hidden mod sends nothing. The engine also checks Hide before
  every ask.
- Timeouts: 20 s per answer, 10 min per song.
- Size caps: answers up to 2 MB, songs up to 300 MB. A file cut off by a cap is deleted.
- Each mod is paced to its own `per_minute`.

## Example: ccMixter (`res/mods/ccmixter/`)

ccMixter's open query service gives Creative Commons songs and remixes, with no account or key needed. This is
the shipped mod, offered on the site as `site/mods/plugins/ccmixter.djsmod`.

`mod.txt`:

```
format = 1
id = ccmixter
name = ccMixter
version = 1.0.0
author = DJ Sugar
kind = service
min_app = 0.1.0
gives = search, audio
hosts = ccmixter.org
```

`service.txt`:

```
[search]
url = https://ccmixter.org/api/query
param.f = json
param.search = {query}
param.search_type = any
param.sort = rank
param.reqtags = -acappella,-sample
param.limit = {limit}
param.offset = {offset}

[hit]
id = upload_id
title = upload_name
artist = user_real_name|user_name
duration = files.0.file_format_info.ps
duration_as = clock
licence = license_name
licence_url = license_url
page = file_page_url

[fetch]
url = https://ccmixter.org/api/query
param.f = json
param.ids = {id}
item = 0
file = files.0.download_url
header.referer = {=file_page_url}

[limits]
per_minute = 30
```

ccMixter serves its files only to requests that name the song's page, so the fetch sends it as `Referer`.

## Example with a key: Jamendo (`res/mods/jamendo/`)

Jamendo's API v3 needs a free client id from <https://devportal.jamendo.com>, and its free tier is for
non-commercial use. None is shipped. The mod declares one instead:

```
[login]
kind = key
label = Jamendo client id
url = https://devportal.jamendo.com

[search]
url = https://api.jamendo.com/v3.0/tracks/
param.client_id = {key}
param.search = {query}
list = results
```

Its row in Settings shows "Needs its Jamendo client id". Copy the id, then press **Paste key**. The key is kept
beside the installed mod as `mods/jamendo.key`. Paste reads the clipboard on computers only in this build.

## Packing

The shipped mods are built from `res/mods/<id>/` by the app's own zip writer (`mods::zip::write`). The test
`the_site_copy_is_the_shipped_files_packed` checks that the site copy matches. To refresh it, run:

```
DJSUGAR_WRITE_MODS=1 cargo test -p djsugar --lib the_site_copy
```

## The catalogue: `site/mods/catalogue.json`

The app's **Extra** tab (after Games) and the website's Mods page read the same list of what can be downloaded:
`https://winnerspiros.github.io/djsugar/mods/catalogue.json`. It is made, never written by hand:

```
cargo xtask catalogue
```

reads every `.djsmod`, `.djsskin`, `.djspack` and `.djscon` under `site/mods/` (checked by the app's own reader),
the built-in skins in `res/skins/`, `site/mods/notes.txt` for each item's summary and licence, and its previews
from `site/img/<kind>s/<file name>-*.webp` (the `-card` one first). The
test `the_committed_catalogue_matches_the_files_on_the_site` fails when the committed file differs from what the
files make, so a file added, changed or removed without running it is caught.

```json
{
  "schema": 1,
  "items": [
    {
      "id": "ccmixter",
      "kind": "mod",
      "name": "ccMixter",
      "author": "DJ Sugar",
      "version": "1.0.0",
      "summary": "Search ccMixter's Creative Commons remixes ...",
      "size": 1395,
      "sha256": "64 lowercase hex digits",
      "file": "mods/plugins/ccmixter.djsmod",
      "previews": ["img/mods/ccmixter-card.webp"],
      "min_app": "0.1.0",
      "licence": "Each song keeps its own Creative Commons licence ...",
      "builtin": false
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `schema` | The catalogue's version, now 1. The app refuses a newer one and asks to be updated. |
| `id` | Letters, digits, `-` and `_`, unique in the list: a mod's `id` from `mod.txt`, else the file's name. |
| `kind` | `mod`, `skin`, `pack` (shown as Sample packs) or `controller`. Unknown kinds are left out. |
| `name`, `author`, `version`, `min_app` | From the file's own `mod.txt`, `skin.txt`, `pack.txt` or `controller.txt`. |
| `summary`, `licence` | From `notes.txt`. |
| `previews` | Every `site/img/<kind>s/<file name>-*.webp`, as paths on the site, `-card` first; the app shows the first. |
| `size`, `sha256` | The file's real size in bytes and SHA-256. The app checks both before it installs anything. |
| `file` | The download, relative to the site's root. Empty for a built-in skin with no download. |
| `builtin` | The skin ships inside the app (its `res/skins/<id>` folder, matched by its `name`): always there, worn from the card, never removed. Its `id` is the folder's, its file and previews keep the site's name. |

Fields neither side knows are passed over, so a later schema 1 may add some. The app reads at most 256 KB and 500
items. It keeps the last good copy, and pictures and downloads, in `extra/` in its data folder. With no network it
shows that copy with a note.

Installs go through the same import as opening the file, and `extra/installed.txt` records the files each one put
in. **Uninstall** takes away just those files: skins as Settings deletes them (Default is worn where one was), and
service mods through their **Remove**. A pack's files are recorded too, so uninstalling a pack takes away what
it brought and leaves everything else alone. A version newer than the one recorded shows **Update**.
