# Streaming services: the registry and Hide

Every service is a module, described once in `crates/app/src/services.rs`:
- `Spec`: its key, the things it gives (`can::SEARCH`, `AUDIO`, `MATCHED`, `VIDEO`, `RADIO`, `CHARTS`, `LYRICS`,
  `LISTS`, `MIXES`, `ART`), its login kind and its hosts;
- service mods (`.djsmod`, see [mods.md](mods.md)) join the same registry at start and when one is installed.

The page is **Settings > Streaming**. It has one row per service, in the hub's order, showing:
- the service's sign-in state: signed in as X, not signed in, or no sign-in needed;
- Sign in or Sign out, using the same flows as the service's tab;
- what the service gives;
- a **Hide** switch.

Below the built-in services come the installed mods, each with **Remove**.

## What Hide does

Hide removes everything the service provides. There are no exceptions: lyrics, tags, artwork, charts and
suggestions go too.

- **Network:** every request made through the shared agent passes the gate (`sugar_net::gate`). A hidden
  service's hosts are refused there, whichever feature asks, and the gate counts asked and refused requests per
  service. Spotify's own socket (librespot) is gated in `spotify::account()`. YouTube's token mint
  (`potoken`) and Google account refresh (`google::renew`) check Hide first.
- **UI:**
  - the hidden service's tab and chips leave the Streaming page;
  - Every-search and Prepare's sources skip it;
  - its chart lists are not offered;
  - it is not picked for suggestions. `hub::suggester()` picks the first shown service that gives a radio, and
    falls back to the songs on the phone.
- **Work in flight:** downloads from the service stop the moment it is hidden, and its suggestions are dropped.
- **Saved things:** songs, sets and mixes from a hidden service keep their data and show as "Unknown service".
  Showing the service again restores them.

The test `hiding_every_service_sends_none_of_them_a_single_request` runs the app's features in their own
process with every service hidden and the gate sealed. It then asserts that no service was asked anything.
