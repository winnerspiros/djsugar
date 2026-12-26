# In-song moves: what DJs do while one song plays

Flow already mixes between songs and plays rare remix moments. This note collects what working DJs do *inside*
a song, how often, where, and per genre, as priors for Flow's perform brain (`crates/app/src/flow/perform.rs`).
The other notes this was meant to build on (heard.md, cookbook.md, toolbox.md, genres.md, craft.md,
prior-art.md) are not in the `rust` tree; this note stands alone until they land.

Sources are tagged [n]; claims without a tag are craft knowledge, marked *unverified*.

## The one rule everyone states

- Moves sit on phrase lines: dance music changes every 8 or 16 bars and effects, jumps and stem moves belong at
  those edges, not mid-phrase [1][2][3]. Hot-cue jumps only sound clean with quantize on and cues on downbeats;
  "choppiness almost always comes from triggering off the beat or jumping mid-phrase" [4].
- Moves earn their power from contrast; overuse is the most common mistake ("the third air horn in two minutes is
  noise") [2]. FX "should be practiced and used sparingly" [5]; the skill includes knowing "when to leave a track
  completely dry" [3]. **Doing nothing is the default move.**
- Mix-to-track alignment of real-world DJ mixes finds transitions and cue points concentrated on downbeats and
  phrase boundaries, with tracks played mostly as released [6][7]: in-song editing is the exception, not the norm.

## Move vocabulary (verified, with where and how often)

| Family | What | Where in the song | How often | Sources |
|---|---|---|---|---|
| EQ/filter ride | Slow low/high cut following the song's energy, thinning before a peak, opening into it | builds, breakdowns, long grooves | continuous in techno (Mills' "compulsive" EQ riding), light elsewhere | [1][3] |
| Build | Filter sweep / riser / loop roll / loop shrink (16->8->4->2->1 beats) into a drop | last 4–8 bars before a drop or chorus; riser starts on a phrase line, ends exactly on the drop | most drops in EDM; on "major transitions, not every one" in house | [2][8] |
| Accent | Echo/delay/reverb throw on the last beat(s) of a phrase, impact on beat 1 of a new section | phrase ends, the gap before a drop | a few per song at most, never over heavy bass | [2][3][9] |
| Live edit: extend | Loop an intro/break to buy time or stretch tension; "a four-bar intro can last four minutes" | intro, breakdown, outro | when needed (mix timing) or for tension | [10][11] |
| Live edit: re-arrange | Jump back to re-trigger a build ("once for a bigger payoff, twice if the crowd is screaming"); repeat a hook; skip a weak second verse; cut to the drop early | build -> build, verse 2 -> chorus/drop | at most once or twice a song, only on strong songs/rooms | [4][12] |
| Vocal moment | Echo-out on a vocal phrase's last word; hook stab repeated "turns a passing line into a chant"; acapella layered over the current instrumental | end of a vocal line; chorus | open-format staple; rare in techno | [3][4][13][14] |
| Sing-along | Kill the instrumental (or all but vocals) on the hook so the room sings | the chorus of a song the room knows | once, at a peak, known anthems only | [14][15] |
| Stem performance | Drop drums for an instant breakdown, bring the bass back "on the one", drums-only bridge, solo a stem | 4–8 bar spans in a groove section | open-format/EDM: common; techno/house: rare | [13][14][15] |
| Tease | Short stab or loop of the next song (often its acapella or hook) over the current one, then back | breakdown or the last chorus before the mix | open-format, hip-hop | [13][16] |
| Double drop | Two tracks' drops aligned on the same downbeat | the drop | DnB signature move; it is a transition, Flow's mix brain owns it | [17][18] |
| Rewind / reload / pull-up | Spinback and restart the song (or its drop) from the top when the room erupts | ~30 s in, or the first drop/chorus | dancehall: "sometimes twice, sometimes five times"; jungle, UKG, DnB: formal convention; house/techno: "sparingly for peak moments" | [19][20][21] |
| Scratch / cut accents | Cuts, backspins, vinyl stops over breaks | breaks, phrase ends, the end of a song | hip-hop backbone | [9][22] |
| Pad / sample drops | Air horn, vocal shot ("rewind", "let's go"), riser, impact | downbeat of a bar, gap before a drop, end of a vocal line | EDM: most drops; hip-hop/dancehall/open-format: peak moments; deep house/minimal/melodic: "rarely, if ever" | [2][19] |
| Tempo push | Nudge the pitch up across a set or a song | across sets | Mills rode pitch; open-format and DnB push tempo; not a per-song move | [1] |
| Key/energy lift | A song or edit a step up; a hook a tone up | last chorus | *unverified*, rare live; Flow's keyshift could do it |  |

## Per genre (priors Flow starts from)

- **Techno**: hypnosis first; vocals, long breakdowns "risk breaking the audience's state". Performance is EQ, FX,
  loops, three-deck layering. Edits: loops yes, re-arranges rare. Rewinds: almost never [1].
- **House / tech house**: phrase-locked 8/16 bars, steady pulse, fewer builds; risers on major transitions only;
  filter rides, light echo throws [1][2].
- **EDM / big room**: FX central, dramatic builds into every drop, hot cues and beat jumps so "there is never a dull
  moment"; one element highlighted at a time [1][2].
- **Hip-hop / R&B**: fast, theatrical; vinyl stops, backspins, cuts, echo liberally, looped intros; routines
  prepared in advance; rewinds on anthems [1][22].
- **Open format**: everything above; acapella over instrumental, stems, teases, hot-cue re-arranges, horns at
  peaks [1][13][14][16].
- **DnB / jungle / UKG / dubstep**: soundsystem lineage: spinbacks, wheel-ups, double drops, quick echo-outs and
  filters "used quickly and intentionally"; MC space over drum sections [1][17][20].
- **Dancehall / reggae**: the rewind is the crowd's verdict, often ~30 s in, repeated; air horns and vocal shots
  are native [19][21].
- **Amapiano / afro house**: long, swaying, log-drum-led grooves; the log drum is the bass; DJs ride filters and the
  log drum's entry and drop it out for breakdowns; South African crowds call for pull-ups too (*partly unverified*;
  production sources [23][24], Pioneer guide [1]).
- **Greek (mainstream club, ellinadiko/laiko/skyladiko)**: songs are known word-for-word; nights are built on
  sing-along choruses and replays of the anthem; DJs drop the music for the room to sing, reload on peak
  choruses, and talk/MC over intros. Skyladiko grew from loud live-stage nightclub shows [25]. *Mostly unverified*:
  no DJ-technique source for Greek clubs was found; treat these as soft priors that the learner must earn.

## How often, in numbers (Flow's starting priors)

Rough, from the sources' wording ("rarely", "sparingly", "most drops"), per song played on its own:

| Genre group | Any in-song move | Edits | Rewinds | Sample drops |
|---|---|---|---|---|
| techno, minimal, deep/melodic | ~0.3 | loops only | ~0 | ~0 |
| house, tech house | ~0.5 | ~0.1 | ~0 | ~0.1 |
| EDM | ~1.5 | ~0.3 | ~0.05 | ~1 |
| hip-hop, open format | ~2 | ~0.5 | ~0.2 | ~0.5 |
| DnB, jungle, UKG | ~1 | ~0.2 | ~0.3 | ~0.3 |
| dancehall, reggae | ~1.5 | ~0.2 | ~0.6 | ~1 |
| amapiano, afro house | ~0.7 | ~0.2 | ~0.1 | ~0.1 |
| Greek club | ~1 | ~0.2 | ~0.3 | ~0 |

These are starting weights only: the learner moves them from how each move went (played out vs called off,
liked, skipped).

## What Flow needs for each

- Phrase grid with real bars (`downs`) and phrase kinds: every move starts and ends on a phrase line.
- Live edits are same-deck jumps between phrases of equal bar position (start <-> start), both inside the song's
  body and ending before the planned mix-out minus a margin, so the set plan still holds; a backward jump adds its
  length to the wall time before the mix, a forward jump removes it.
- Room energy, time since the last move, the listener's hands: the shared remix features.
- Genre priors from the table above, learned per family.

## Gaps

- No measured per-genre move rates (counts per hour) exist in public data; [6][7] measure transitions, not in-song
  edits. Annotating a few famous sets (Boiler Room, Mixmag Lab) for edits and rewinds would ground the table.
- Greek and amapiano technique sources are thin; the priors there are guesses.
- Scratch accents, double drops and teases need a second deck or a capture; Flow covers teases through its remix
  layers (captured samples), not as a perform family yet.

## Sources

1. Pioneer DJ blog, "We uncover the mixing techniques behind every major genre":
   https://blog.pioneerdj.com/djtips/we-uncover-the-mixing-techniques-behind-every-major-genre/
2. CrossMix, "DJ Sound Effects: When to Use Risers, Impacts and Air Horns": https://crossmix.site/guides/dj-sound-effects
3. Ora DJ, "DJ effects without overdoing it": https://www.ora-dj.com/dj-academy/effects/dj-effects
4. GreenHitz, "How to Use Hot Cues to Remix a Track Live on CDJs":
   https://greenhitz.com/blog/use-hot-cues-remix-track-live-cdjs
5. DJ Courses Online, "3 Tips On Using DJ Effects": https://djcoursesonline.com/dj-blog/2018/7/9/3-tips-on-using-dj-effects
6. Kim et al., "A computational analysis of real-world DJ mixes using mix-to-track subsequence alignment", ISMIR
   2020: https://arxiv.org/pdf/2008.10267v1
7. Schwarz & Fourer, "Methods and Datasets for DJ-Mix Reverse Engineering": https://hal.science/hal-02172427/document
8. EDM Ghost Production, "DJ Looping Techniques": https://edm-ghost-production.com/dj-knowledge-base/dj-looping-techniques
9. Maxim Schunk, "DJ Effects Explained": https://maximschunk.com/news/dj-effects-explained-guide
10. DJ Foundations, "How to Use Loops When DJing": https://djfoundations.com/how-to-use-loops
11. Vajra, "4 Things You MUST Do To Every Track" (32-beat loop): https://www.vajra.to/a/4-things-you-must-do-to-every-track
12. GreenHitz, "Hot cues for live remixing": https://greenhitz.com/blog/hot-cues-live-remixing-record-pool-edits
13. GreenHitz, "Layer acapellas over instrumentals": https://greenhitz.com/blog/layer-acapellas-over-instrumentals-live-mashups
14. Ora DJ, "DJ stems: acapellas, mashups and stem transitions": https://www.ora-dj.com/dj-academy/effects/stems-and-mashups
15. Blackout Audio, "How to DJ With Stems": https://blackoutaudio.com/blogs/gear-guides/how-to-dj-with-stems
16. Blackout Audio, "How to DJ Hip-Hop and Open Format Sets":
    https://blackoutaudio.com/blogs/gear-guides/how-to-dj-hip-hop-and-open-format-sets
17. Club 174, "Double drops in drum and bass": https://club-autonomic.com/djing/double-drops/
18. DJ Tutor, "The drum and bass double drop": https://www.djtutor.com/library/drum-n-bass-double-drop-tutorial?course_id=24
19. Jamaica Music Atlas, "Wheel and come again: the pull-up": https://jamaicamusicatlas.com/story/wheel-and-come-again-the-pull-up
20. Vibes, "Reload / Rewind": https://vibesdj.io/glossary/reload-rewind
21. Mixmag, "How Jamaican soundsystem culture changed dance music forever":
    https://mixmag.net/feature/how-jamaican-soundsystem-culture-changed-dance-music-forever
22. Hip Hop Education Archive, "DJing": https://thehiphoparchive.org/elements/djing
23. Maxim Schunk, "Amapiano's Global Rise": https://maximschunk.com/news/amapiano-global-rise-2026
24. GreenHitz, "Build an Afrobeats and Amapiano Set": https://greenhitz.com/blog/build-afrobeats-amapiano-club-set
25. Wikipedia, "Skiladiko": https://en.wikipedia.org/wiki/Skiladiko
