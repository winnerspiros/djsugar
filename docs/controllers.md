# Controller mappings: where they come from and how they become our own

## Origin of the bundled JavaScript

`res/controllers` holds 272 JavaScript files beside the `.midi.xml`/`.hid.xml` mappings. None of them is DJ Sugar's
own code. They are mapping scripts written for another open-source DJ app's controller API (the
`engine.getValue`/`midi.sendShortMsg` globals that `crates/port/js` and `crates/port/controllers/src/prelude.js`
emulate):

| Group | Files | Where from |
| --- | --- | --- |
| Identical to that app's `res/controllers` at commit `0fffd3d0d07b755c34c1730f7b87afadd8f2be19` | 127 | copied unchanged (GPL-2.0-or-later) |
| Same file name, edited here (bug fixes to named controls, hot cue go-and-loop, ...) | 23 | copied, then changed |
| Not in that tree: community mappings for the same API (forum, wiki and GitHub authors, plus the Xone K3 libraries) | 123 | copied from their authors' repositories |

The 23 edited files (by their code names; `res/controllers-renamed.tsv` gives each file's earlier name): r2000, vms2,
ot, tw, first-mix, console-4mx, rmx, mp3, p1n, dsc-pro, mt3, mtpl, ns4fx, ns6ii, ns7, ctl400, flx4, sb, sb3, bp,
dj2-ie, scs1d, scs1m.

Each file keeps its authors' notices and licence, so shipping them is lawful under the GPL, but it breaks the rule
that the app holds no copied code. They are data the app runs, not part of the Rust build, and
`crates/port/controllers/src/prelude.js` (the one script of ours) exists only to run them.

## The way out: DJ Sugar's own mapping format

The app already has its own declarative format, read by Rust: `crates/port/controllers/src/format.rs`
(`*.djsugar-mapping`, JSON). A row binds a MIDI message to a control (`bind`), to a DJSugarScript line
(`script`: `play`, `toggle`, `adjust`, `jog`, `touch`, `scratch`, `hot_cue`, `loop`, `set_var`, ...;
see `crates/port/script/src/verbs.rs`), with layers (`shift`), takeover and lights. Both Xone K2 mappings
(`k2-2decks`, `k2-mixer`) are written this way and are picked before the stock K2 file
by `manager.rs`'s own-first table.

A converted controller needs no JavaScript: its rows carry the MIDI facts (status and note numbers, which are the
hardware's, from its maker's MIDI chart) and our own lines for what the copied script did.

## Plan

1. One controller at a time, most used first: DDJ-FLX4, DDJ-400, DDJ-FLX2, DDJ-200, Hercules DJControl Inpulse
   200/300/500 and MIX, Numark Mixtrack Pro FX / Platinum FX, Mixtrack Go, Traktor S2/S4 MK3 (HID), Denon MC7000.
2. For each: write `<name>.djsugar-mapping` from the maker's MIDI chart (not from the copied script), covering
   transport, mixer, jog (touch + scratch), browse/load, pads in hot cue, loop and sampler modes, and lights.
   Add a test that it loads and that every row names a real control (as the K2's do).
3. Try it on the hardware (or the controller simulator in the app's tests), then add it to the own-first table in
   `manager.rs`. Only then delete that controller's `.js` and `.midi.xml`.
4. The JS engine stays as the fallback until the last bundled script is gone; mappings a DJ imports keep working
   through it after that.
5. Order of work and status are tracked in `docs/controller-status.txt`.

Until a controller is converted, its copied mapping stays: removing it would drop support for that hardware.

## File names

Built-in files carry short code names from the model (`flx4.midi.xml`, `mtpfx.midi.xml`), never a maker's or product
line's name. Nothing matches by file name: a MIDI port is matched against the `<info><name>` inside each mapping, an
HID device against the USB ids in its `<devices>`, so a mapping the DJ adds may be called anything.
`res/controllers-ports.tsv` holds 11,855 port names and HID ids (as Windows, macOS, Linux, Android and Bluetooth name
them) with the mapping each picks; a test checks every one still does.

## The .djscon format

A `.djscon` is one controller mapping, as a folder or zipped into one file:

- `controller.txt`: `key = value` lines. `format = 1`, `name` (the words a MIDI or Bluetooth port's name is matched
  against), `author`, `device`, one `usb = vendor_id=0x2b73 product_id=0x0045 ...` line per device it is for (HID
  devices are matched by these), optional `port = DDJ-FLX4*` patterns (`port windows`, `port macos`, `port linux`,
  `port android` for one system; `*` for anything), `script = scripts/x.js prefix=X` in the order they run (`lib/`
  names a shared script that ships with the app), `info <tag>` lines, and a `[setting]` section per setting.
  A value going on over lines continues with `  | `.
- `bindings.txt`: one line per message, `deck1 play = note 0x90 0x0B [options] [# note]`, then one per light,
  `out deck1 play_indicator -> note 0x90 0x0B [on= off= min= max=]`. `deck1`, `sampler3`, `preview1`, `master`,
  `library` stand for their bracketed groups; any other group is written as it is.
- `scripts/`: the scripts, unchanged.

XML mappings (.midi.xml / .hid.xml) with their scripts, as shared on forums, convert both ways. Importing one in
Settings (a single `.xml`, a folder, or a `.zip` of an `.xml` and its `.js` files), or putting one in the folder of
the DJ's own mappings by hand, turns it into a `.djscon` there; each is read back and compared before it is kept,
and what can't convert is reported with why. The controller menu hands the running mapping on as a `.djscon` or as
a zip of an XML mapping and its scripts. In bulk:

    cargo xtask controllers to-djscon INPUT... OUT_DIR
    cargo xtask controllers to-xml PACKAGE... OUT_DIR

A test converts every built-in mapping to a `.djscon`, back to an XML mapping and in again, and checks the
controls, messages, options, lights, settings and scripts come back the same each time.
